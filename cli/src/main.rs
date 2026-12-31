mod api;
mod apps;
mod ask;
mod auth;
mod awake;
mod blobs;
mod codestorage;
mod connected;
mod gardener;
mod home;
mod mcp;
mod notice;
mod offload;
mod operator;
mod quote;
mod search;
mod session;
mod sync;
mod waiting;
mod watch;

#[cfg(test)]
mod mockcs;

use fragment_templates::ALL as TEMPLATES;

use crate::api::{encode_q, Code, CodedError};
use crate::codestorage::{Author, CodeStorage, CsError, Wants, LIVE};
use crate::sync::{Mode, SyncOptions};
use anyhow::{anyhow, Context, Result};
use clap::{Parser, Subcommand};
use fragment_core::price::{dollars, USD};
use fragment_proto::ledger::{LedgerStatus, Standing};
use fragment_proto::{
    CallGrant, CallGrantList, CallGrantRemoved, ChannelPage, Created, FragmentList, FragmentStatus, IdentityView, InviteList, Member, MemberList, OpResult, Posted, PutCallGrant, PutSecret, Rotated,
    Run, RunList, SecretList, Shared, Visibility,
};
use serde::Serialize;
use serde_json::{json, Value};
use std::io::{IsTerminal, Read};
use std::path::{Path, PathBuf};

const GUIDE: &str = include_str!("../GUIDE.md");
const SKILL: &str = include_str!("../SKILL.md");
/// The platform the CLI calls when nothing names another: production's.
/// `fragment login --host` (or `fragment host`) saves another in the
/// config, so a preview's or a dev stack's is typed once.
const DEFAULT_HOST: &str = "https://finite.chat";
/// The CLI's version: a release's, which its build names
/// (`FRAGMENT_CLI_VERSION`, .github/workflows/release.yml), else
/// cli/Cargo.toml's.
pub const VERSION: &str = match option_env!("FRAGMENT_CLI_VERSION") {
    Some(v) => v,
    None => env!("CARGO_PKG_VERSION"),
};

#[derive(Parser)]
#[command(name = "fragment", version = VERSION, about = "make and run fragments: a folder in git, an app of operations and jobs, channels, members; on Cloudflare")]
struct Cli {
    /// Host base URL (else FRAGMENT_HOST, else the config's, which `fragment
    /// login` saves, else https://finite.chat)
    #[arg(long, global = true)]
    host: Option<String>,
    /// Machine-readable output: one-line {"ok":true/false} envelope on stdout
    /// (also via FRAGMENT_OUTPUT=json)
    #[arg(long, global = true)]
    json: bool,
    /// Log every signed request to stderr (stdout stays clean)
    #[arg(short = 'v', long, global = true)]
    verbose: bool,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Make a nostr key (or use the one you have) and add it to you: it
    /// prints a code, which you type at the host's /cli page, signed in, in
    /// a browser (--force makes a new key)
    Login {
        #[arg(long)]
        force: bool,
        /// Print the code and the page to type it at, and return (run `fragment login` again once it is typed)
        #[arg(long)]
        no_wait: bool,
        /// Print the page's address instead of opening a browser
        #[arg(long)]
        no_browser: bool,
    },
    /// Who the host says you are: your identity, email, this key, your other keys
    Whoami,
    /// Your keys: list them, rotate this one (a new key replaces it and
    /// keeps every grant), or revoke one
    Keys {
        #[command(subcommand)]
        sub: Option<KeysCmd>,
    },
    /// Set the default host (or show it, with no argument)
    Host {
        /// Base URL, e.g. http://127.0.0.1:8790
        url: Option<String>,
    },
    /// Create a fragment (empty, or from one of the platform's templates)
    Create {
        name: String,
        /// public | link (default) | members
        #[arg(long)]
        visibility: Option<String>,
        /// Start from one of the platform's templates (the host refuses any
        /// other, naming them; `fragment guide` says what each is): a blessed
        /// one runs the platform's current release, the others are copied in
        /// as its first commit
        #[arg(long)]
        template: Option<String>,
        /// Its title, over its template's
        #[arg(long, requires = "template")]
        title: Option<String>,
        /// Show the share link and the webhook URL (they
        /// are credentials: `fragment open` shows the links later)
        #[arg(long)]
        show_tokens: bool,
    },
    /// List fragments you have a role on
    List,
    /// Who has access to each fragment you own: who can open it, who is in
    /// (by email, with their role), and the invites waiting
    Access,
    /// Status of a fragment (pins, urls, tokens, counts)
    Status { name: String },
    /// Read the event log (--since is an event ID cursor; --tail shows the last N)
    Events {
        name: String,
        /// Show events after this event ID
        #[arg(long, default_value = "0", conflicts_with = "tail")]
        since: u64,
        /// Show only the newest N events (at most 500)
        #[arg(long)]
        tail: Option<u64>,
    },
    /// Print the manifest
    Manifest { name: String },
    /// Change a fragment's display name and deploy it (its address stays put)
    Rename { name: String, title: String },
    /// Generate, upload or remove an app's icon (optional; never part of create/deploy)
    Icon {
        #[command(subcommand)]
        sub: apps::IconCmd,
    },
    /// Request a fresh preview screenshot; returns while the browser works
    Preview { name: String },
    /// Show an app's public address, or claim one (first come, stays with this app)
    Address { name: String, label: Option<String> },
    /// Sync a local folder with the fragment's code.storage repo
    /// (default: bidirectional mirror)
    Sync {
        name: String,
        #[arg(long, default_value = ".")]
        dir: PathBuf,
        /// Keep syncing continuously (OS events + live channel + sweeps)
        #[arg(long)]
        watch: bool,
        /// push: local→repo only; pull: repo→local only (never deletes
        /// without --prune); mirror: bidirectional (default)
        #[arg(long)]
        mode: Option<String>,
        /// In pull mode, delete local files that were deleted remotely
        #[arg(long)]
        prune: bool,
        /// Pull what is live (the files served), not main: into the folder
        /// only, deletions included
        #[arg(long, conflicts_with_all = ["mode", "watch"])]
        live: bool,
        /// Allow a mass deletion to propagate (the guard refuses otherwise)
        #[arg(long)]
        apply_mass_delete: bool,
    },
    /// Audit a folder against main, or confirm a Brain page on main and in search
    Verify {
        name: String,
        #[arg(long, default_value = ".")]
        dir: PathBuf,
        /// Compare this Brain path with the same path under --dir (editor access)
        #[arg(long)]
        page: Option<String>,
        /// Compare with this file instead, as in fragment write --from
        #[arg(long, requires = "page", conflicts_with = "dir")]
        from: Option<PathBuf>,
    },
    /// Find local changes since the last sync under a folder. Reads only, offline
    Checkouts {
        #[arg(long)]
        dir: PathBuf,
    },
    /// Delete a fragment you own, for everyone in it: its pages, data and
    /// files go, and its name is free. At a terminal it asks you
    /// to type its name first, unless --yes
    Rm {
        name: String,
        /// Delete without asking (only a terminal asks)
        #[arg(long)]
        yes: bool,
    },
    /// Archive a fragment in your own lists (for you alone: no one else's
    /// change); `fragment unarchive` brings it back
    Archive { name: String },
    /// Bring a fragment you archived back into your lists
    Unarchive { name: String },
    /// Deploy: sync (if --dir), then move the `live` ref to main's tip.
    /// Prints the canonical URL. History is git history (`fragment drafts`).
    Deploy {
        name: String,
        #[arg(long)]
        dir: Option<PathBuf>,
        #[arg(long)]
        note: Option<String>,
    },
    /// List deploy history (commits of the `live` ref; newest is live)
    Drafts { name: String },
    /// Roll `live` back to an earlier deploy (default: the one before live)
    Rollback {
        name: String,
        /// Deploy commit SHA to roll back to (see `fragment drafts`)
        #[arg(long)]
        to: Option<String>,
    },
    /// Scaffold + create + deploy in one command; prints share link + webhook URL
    Init {
        /// Fragment name (also the folder name, created in the current dir)
        name: String,
        /// Template name: todo (default) | blank | inbox | notes | calories | changelog | doc | slides | studio | board (`fragment new --list`)
        #[arg(long)]
        template: Option<String>,
        /// Display name (default: derived from the app's label, never the template's "Blank")
        #[arg(long)]
        title: Option<String>,
    },
    /// List runs (jobs and triggered operations; --status held shows parked failures), or show one
    Runs {
        name: String,
        /// Show this run in full (input, output, error)
        run: Option<u64>,
        /// Filter by status: queued | running | succeeded | held | blocked
        #[arg(long)]
        status: Option<String>,
        #[arg(long, default_value = "30")]
        limit: u64,
    },
    /// List a fragment's triggers (cron, channel, files, installed, woke) and what is paused
    Triggers { name: String },
    /// The deployment's operators: an operator key, wiping a person, and
    /// the admin (people, orgs, comped seats, trial codes, billing's
    /// health, the log of what operators did)
    Operator {
        #[command(subcommand)]
        sub: OperatorCmd,
    },
    /// Export everything that is yours (your fragments and your agents',
    /// your computer's newest save, the names of what others share with
    /// you) as one tar file: starts an export, or finds the one building,
    /// waits for it, and downloads it (docs/api.md, Export)
    Export {
        /// Where to write it (default: fragment-export-<date>.tar here)
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Your usage ledger: your credit, your plan, what you may still
    /// spend, and this month's spend by fragment (your fragments' hosting
    /// and AI, and your agents' models, bill you)
    Ledger {
        #[command(subcommand)]
        sub: Option<LedgerCmd>,
    },
    /// What a planned job would cost, priced with the book your ledger
    /// charges with, and what you have left this month (an agent: its
    /// owner's). Items one after another, each a name (an operator key, a
    /// part of one, or a model) and its amounts: `fragment quote
    /// elevenlabs:character 60000chars`, `fragment quote perplexity:call 40x
    /// 1048576px`, `fragment quote cheap 2000in 500out 40x`. Spends
    /// nothing; with no items, what is left
    Quote {
        /// Each item's name, then its amounts: `<n>` or `<n>x` its calls,
        /// `<n>in` `<n>cached` `<n>write` `<n>out` a model's tokens a call,
        /// `<n>` and a unit (`60000chars`) a key's units a call
        items: Vec<String>,
    },
    /// A fragment's monthly cap, which you own: past it, AI steps and agent
    /// turns stop for everyone but you until next month (default $5)
    Cap {
        name: String,
        /// Dollars a month, or `default`
        usd: String,
    },
    /// Pause an operation's triggers (calls still work)
    Pause { name: String, op: String },
    /// Unpause an operation's triggers (also after an auto-pause)
    Unpause { name: String, op: String },
    /// Re-run a held or blocked run with its original input (after fixing the code)
    Replay { name: String, run: u64 },
    /// Rotate a fragment's tokens (the owner, or their agent for them; default: the inbox token and the share link)
    Rotate {
        name: String,
        /// rotate only the inbox token
        #[arg(long)]
        inbox: bool,
        /// rotate only the view token
        #[arg(long)]
        view: bool,
    },
    /// Manage secrets: each names the hosts it may go to; values come from
    /// the environment or stdin, never the command line
    Secret {
        #[command(subcommand)]
        sub: SecretCmd,
    },
    /// Manage cross-fragment invoke grants (`job.invoke`): grant an owned
    /// private app permission to call one operation on another fragment
    Grant {
        #[command(subcommand)]
        sub: GrantCmd,
    },
    /// Configure, inspect, or manually trigger a brain's designated Gardener
    /// routine (off on empty brains, auto-enabled daily on first chute, $0 on
    /// quiet days when pending == 0)
    Gardener {
        #[command(subcommand)]
        sub: GardenerCmd,
    },
    /// Your Vault: secrets your agents use without holding them (a token,
    /// a bot's, a Nostr key). A value is read from a hidden prompt or
    /// stdin, never the command line, and never shown again
    Vault {
        #[command(subcommand)]
        sub: VaultCmd,
    },
    /// A fragment's members: list, add, remove, or leave
    Members {
        #[command(subcommand)]
        sub: MembersCmd,
    },
    /// Invites waiting on an email (`members add` makes them)
    Invite {
        #[command(subcommand)]
        sub: InviteCmd,
    },
    /// The invites waiting for your yes (an agent: its owner's, acting for
    /// them): list them, or accept or decline one
    Invites {
        #[command(subcommand)]
        sub: Option<InvitesCmd>,
    },
    /// See or change who owns an app
    Owner {
        #[command(subcommand)]
        sub: OwnerCmd,
    },
    /// List or answer offers for you or your org
    Moves {
        #[command(subcommand)]
        sub: Option<MovesCmd>,
    },
    /// A connected service, as this agent (on a computer): call its API
    Connection {
        #[command(subcommand)]
        sub: ConnectionCmd,
    },
    /// Call an operation; prints its result (a retry with the same --id is a replay)
    Call {
        name: String,
        op: String,
        /// The input, as JSON; @<file> reads it from a file, - from stdin
        /// (for inputs over the 128 KiB a Linux argument holds)
        #[arg(long, default_value = "{}")]
        input: String,
        /// The operation id (default: a fresh one)
        #[arg(long)]
        id: Option<String>,
    },
    /// A fragment's blobs: bytes by their hash, which its pages read at
    /// `__blob/<sha256>` (viewers and up)
    Blob {
        #[command(subcommand)]
        sub: BlobCmd,
    },
    /// Move a file or folder off this disk into a members-only fragment
    /// you edit: copied, read back and checked, and only then removed
    /// here, a note (`<name>.offloaded.md`) left in its place. `--back`
    /// brings it back from that note, checked; the fragment keeps its copy
    Offload {
        /// The file or folder to move; with --back, its note (or where it was)
        path: PathBuf,
        /// The fragment it goes into
        #[arg(long, required_unless_present = "back", conflicts_with = "back")]
        into: Option<String>,
        /// Bring it back from its note
        #[arg(long)]
        back: bool,
    },
    /// Search fragments' own indexes by their words and their meaning, as
    /// one (a reader's, in each): each result a section of one of their
    /// sources, best first, named by its fragment, with a snippet. `--json`
    /// also says how each fragment answered
    Search {
        /// What to find, in words
        query: String,
        /// The fragments to search (`--in parent,research,delivery`; one is
        /// `--in notes`)
        #[arg(long = "in", value_delimiter = ',', required_unless_present = "all", conflicts_with = "all")]
        fragments: Vec<String>,
        /// Your brains and your Session Archive (not the ones you
        /// archived), 32 at most, by name
        #[arg(long)]
        all: bool,
        /// How many results, at most (1 to 50; 10 unnamed)
        #[arg(long)]
        limit: Option<usize>,
        /// By words and meaning (the default), words alone, or meaning alone
        #[arg(long, value_parser = ["hybrid", "lexical", "semantic"])]
        mode: Option<String>,
        /// Only sources with this field (`--field kind=chat`); each named is required
        #[arg(long = "field", value_name = "NAME=VALUE")]
        fields: Vec<String>,
        /// Only sections at or after this time (RFC 3339)
        #[arg(long)]
        after: Option<String>,
        /// Only sections before this time
        #[arg(long)]
        before: Option<String>,
    },
    /// Serve tools to an MCP client (Claude Code, Codex) over stdio: a
    /// fragment's described operations, its queries and with --write its
    /// mutations and jobs too; or, naming none, every fragment you reach
    /// (list, describe, query, read, search, and with --write call an
    /// operation that changes one, or make one from a template).
    /// `claude mcp add fragment -- fragment mcp`
    Mcp {
        /// The fragment whose operations are the tools; none: every fragment you reach
        name: Option<String>,
        /// Serve what changes state too: a fragment's mutations and jobs,
        /// or making a fragment; without it, reads alone
        #[arg(long)]
        write: bool,
    },
    /// List what your apps are waiting on you for (docs/api.md, "Waiting
    /// on you"): each wait's fragment, channel and seq, its title, and the
    /// answers it takes. `waiting answer` answers one, as yourself
    Waiting {
        #[command(subcommand)]
        sub: Option<WaitingCmd>,
        /// Whose: an agent's owner, as far as the agent may read for them
        /// (on an agent's computer, its owner already)
        #[arg(long = "for")]
        whom: Option<String>,
    },
    /// Post a record to a channel fragment.json declares with a post role;
    /// prints the record (a retry with the same --id appends nothing)
    Post {
        name: String,
        channel: String,
        /// The record's body, as JSON
        #[arg(long)]
        body: String,
        /// The post's id (default: a fresh one)
        #[arg(long)]
        id: Option<String>,
    },
    /// Ask another of your agents (an agent: of its owner's) something, in
    /// a chat of the two of you and your owner, made the first time (a
    /// person: their direct chat with it), or in --chat; prints the chat
    /// and the question's record. Its answer comes in that chat; --wait
    /// prints it; --return-to brings it back to you as a new turn
    Ask {
        /// The agent: its label or fragment (`fred`, `fred--k3x9`), or its identity
        agent: String,
        /// What to ask it
        text: String,
        /// Ask in this chat instead (each of you two not in it is added, as its
        /// owner's agent may)
        #[arg(long)]
        chat: Option<String>,
        /// Wait for its answer and print it: at most SECS seconds (default
        /// 150, under an agent's terminal's own 180 s; at most 1800)
        #[arg(long, value_name = "SECS", num_args = 0..=1, default_missing_value = "150")]
        wait: Option<u64>,
        /// An agent's: once the asked agent's turn is over, its answer comes
        /// back to this chat (the one you ask from) as a new turn of yours,
        /// however long it takes and whether or not you still run
        #[arg(long, value_name = "CHAT", conflicts_with = "wait")]
        return_to: Option<String>,
        /// The question's post id (a retry with the same --id posts nothing again)
        #[arg(long)]
        id: Option<String>,
    },
    /// List a fragment's channels, or read one (--follow keeps streaming)
    Channel {
        name: String,
        channel: Option<String>,
        /// Records after this sequence number
        #[arg(long, default_value = "0")]
        after: i64,
        /// Keep streaming new records (one JSON line each)
        #[arg(long)]
        follow: bool,
    },
    /// Show or set who can see a fragment: public | link | members (where
    /// nothing is shared beyond its members, a private home's, members alone)
    Visibility { name: String, value: Option<String> },
    /// Show or change an agent's name and picture, as every page shows it:
    /// its agent fragment's title and its avatar.png, set at once
    Agent {
        /// The agent fragment (`juniper--k3x9`); an agent on a computer
        /// names itself by leaving it out
        agent: Option<String>,
        /// Its new name
        #[arg(long, value_name = "NAME")]
        name: Option<String>,
        /// Its picture: a PNG, JPEG, WebP or GIF of at most 256 KiB
        #[arg(long, value_name = "FILE", conflicts_with = "no_picture")]
        picture: Option<PathBuf>,
        /// Take its picture away
        #[arg(long)]
        no_picture: bool,
    },
    /// A fragment's scheduled records: at each minute a cron names (UTC),
    /// it appends a record to one of its channels, as itself, which its
    /// channel triggers, pages and the computers following it take from
    /// there (an agent's routine is one on its own `tasks`). Editors add
    /// and change them, viewers list them; on an agent's computer the
    /// fragment is the agent's own unless named
    Schedule {
        #[command(subcommand)]
        sub: ScheduleCmd,
    },
    /// Comments on an app's pages: what its members pointed at and said,
    /// for its people and for an agent asked to act on them. Each first
    /// comment names its element (selector, tag, text, a start of its HTML,
    /// its size) and the page it is on; act on it, then resolve it
    Comment {
        #[command(subcommand)]
        sub: CommentCmd,
    },
    /// As an agent on a computer, from a turn: keep it awake for a job your
    /// turn leaves running (a build, a crawl), up to 8 hours at a time. Its
    /// owner sees why, and can stop it. `--end` lets it sleep again
    Awake {
        /// Why it stays awake, in one line its owner reads
        #[arg(conflicts_with = "end")]
        reason: Option<String>,
        /// For how long: 90m, 2h, 1h30m (asking again moves the end later)
        #[arg(long = "for", value_name = "TIME", conflicts_with = "end")]
        time: Option<String>,
        /// End your hold: it sleeps as it would have
        #[arg(long)]
        end: bool,
    },
    /// An agent's home brought here from wherever it ran: what an import
    /// would bring (`survey`), and its files copied out (`extract`)
    Home {
        #[command(subcommand)]
        sub: home::HomeCmd,
    },
    /// An agent's past conversations, in your Session Archive
    Session {
        #[command(subcommand)]
        sub: session::SessionCmd,
    },
    /// Print one file at main through the platform (no folder, no git), as
    /// its viewers may: what an agent reads of a fragment shared with it
    Read {
        name: String,
        /// The repo path, relative (`garden/wiki/launch.md`)
        path: String,
    },
    /// Write text files to main through the platform (no folder synced, no
    /// git): one from --text or --from, or several from --dir in one commit
    /// that lands whole or not at all. What an agent on a computer uses.
    /// `fragment deploy` puts it live.
    Write {
        name: String,
        /// The repo paths, relative (`site/index.html`, `garden/raw/note.md`):
        /// one with --text or --from, at most 16 with --dir
        #[arg(required = true)]
        paths: Vec<String>,
        /// Its text from a file, or `-` for stdin
        #[arg(long, conflicts_with_all = ["text", "dir"])]
        from: Option<PathBuf>,
        /// Its text
        #[arg(long, conflicts_with = "dir")]
        text: Option<String>,
        /// Several files in one commit: each path's file under this folder
        #[arg(long)]
        dir: Option<PathBuf>,
        /// The commit's message
        #[arg(long)]
        message: Option<String>,
    },
    /// Post to a fragment's inbox (webhook-style, token auth). The token is
    /// read from FRAGMENT_INBOX_TOKEN, else stdin, never the command line
    /// (`ps` and shell history keep it), and sent in a header
    Inbox {
        name: String,
        #[arg(long)]
        payload: String,
        #[arg(long, default_value = "fragment-cli")]
        source: String,
    },
    /// Print the canonical and inbox URLs
    Open { name: String },
    /// Print the agent guide (start here if you are an agent)
    Guide,
    /// Print a SKILL.md that teaches a coding agent (Claude Code, Codex) to use fragment
    Skill,
    /// Scaffold a fragment folder from a template
    New {
        /// Target directory (created if missing)
        dir: Option<PathBuf>,
        /// Template name: todo (default) | blank | inbox | notes | calories | changelog | doc | slides | studio | board (`fragment new --list`)
        #[arg(long)]
        template: Option<String>,
        /// List available templates
        #[arg(long)]
        list: bool,
    },
}

#[derive(Subcommand)]
enum OperatorCmd {
    /// Make an operator key: a new key's secret in a file of its own (0600,
    /// never overwritten, never printed); prints its npub, to list in the
    /// deployment's `operators`. It is held by no person, so a wipe never
    /// removes it
    Key { path: PathBuf },
    /// Wipe a person (an email, or an npub): everything theirs and their
    /// agents' is deleted, and their email and sign-in freed, so their
    /// next sign-in is a new person. --dry-run says what it deletes and
    /// changes nothing; --yes deletes it (again: it goes on where it
    /// stopped)
    Wipe {
        person: String,
        #[arg(long, conflicts_with = "yes")]
        dry_run: bool,
        #[arg(long)]
        yes: bool,
        /// The operator key's file (else FRAGMENT_OPERATOR_KEY_FILE, else
        /// this machine's own key)
        #[arg(long)]
        key_file: Option<PathBuf>,
    },
    /// FIN-352's census: of everyone's fragments, how many of each kind
    /// hold a key or a door, and how many of those are open by their link
    /// or public; and, by name, each agent fragment shared beyond its
    /// owner (FIN-544). No other names
    Reach {
        #[arg(long)]
        key_file: Option<PathBuf>,
    },
    /// List people, a page at a time; --q finds them by the start of their email
    People {
        #[arg(long)]
        q: Option<String>,
        #[arg(long)]
        after: Option<String>,
        #[arg(long)]
        key_file: Option<PathBuf>,
    },
    /// One person: their seat (and whether they let its computer sleep),
    /// org, ledger and computer
    Person {
        npub: String,
        #[arg(long)]
        key_file: Option<PathBuf>,
    },
    /// Pin a person's computer to one of the deployment's images (or back to
    /// the default): its next start runs it, and awake, its owner is told an
    /// update is ready
    Pin {
        npub: String,
        image: String,
        #[arg(long)]
        key_file: Option<PathBuf>,
    },
    /// Move an agent's SimpleX link from its person's computer into a
    /// SimpleX connector of theirs, on a door of its own: the same contact
    /// in their SimpleX app, its databases carried, nothing for them to
    /// do; their old SimpleX chat archived. Alone (or --dry-run) it says
    /// what it would do next and changes nothing; --yes moves it, going on
    /// where it stopped; --back takes it back to the computer from
    /// wherever it stopped
    SimplexMove {
        /// The person (an npub)
        npub: String,
        /// The agent fragment (`<label>--<suffix>`)
        agent: String,
        #[arg(long, conflicts_with_all = ["yes", "back"])]
        dry_run: bool,
        #[arg(long, conflicts_with = "back")]
        yes: bool,
        #[arg(long)]
        back: bool,
        #[arg(long)]
        key_file: Option<PathBuf>,
    },
    /// Start a person's computer from one of the saves it keeps (its
    /// number, as `person` lists them), while it is asleep or won't wake:
    /// its next start restores that save, and the newer are set aside, kept
    /// for a while and exportable, never restored by a start
    StartFrom {
        npub: String,
        save: u64,
        #[arg(long)]
        key_file: Option<PathBuf>,
    },
    /// List orgs, a page at a time: seats, admins, Stripe status
    Orgs {
        #[arg(long)]
        after: Option<String>,
        #[arg(long)]
        key_file: Option<PathBuf>,
    },
    /// Comp a seat for an email: in --org, else the org its person is in,
    /// else a new org of one (the email is mailed). Someone in another org
    /// than --org is offered it, and moves once they accept it
    Comp {
        email: String,
        /// seat (a computer that sleeps) or always-on
        #[arg(long, default_value = "seat")]
        kind: String,
        #[arg(long)]
        org: Option<String>,
        #[arg(long)]
        key_file: Option<PathBuf>,
    },
    /// End a comped seat (its row's id, as `comp` and `orgs` print it)
    Uncomp {
        seat: String,
        #[arg(long)]
        key_file: Option<PathBuf>,
    },
    /// Trial codes: list them, or make one of the always-on seat (--name …), or mail one (--send <id> --to <email>)
    Trials {
        #[arg(long)]
        name: Option<String>,
        #[arg(long, default_value = "7")]
        days: u32,
        #[arg(long, default_value = "10")]
        capacity: u64,
        #[arg(long)]
        send: Option<String>,
        #[arg(long)]
        to: Option<String>,
        #[arg(long)]
        key_file: Option<PathBuf>,
    },
    /// Billing's health: orgs paying, seats, the push queues, what is failing
    Health {
        #[arg(long)]
        key_file: Option<PathBuf>,
    },
    /// Start platform objects by the ids Cloudflare lists them under, each
    /// as a call would, its schema made current (one made before versioned
    /// schemas adopted): says which refused, and how many are ready
    Wake {
        /// Registry, Principal, Ledger, Fragment or Computer
        class: String,
        /// A file of their ids, one a line
        ids: PathBuf,
        #[arg(long)]
        key_file: Option<PathBuf>,
    },
    /// What operators did, newest first
    Log {
        #[arg(long)]
        before: Option<u64>,
        #[arg(long)]
        key_file: Option<PathBuf>,
    },
    /// Publish a broadcast notification to users (`POST /api/admin/notifications`)
    Notify {
        #[arg(long)]
        title: String,
        #[arg(long)]
        text: Option<String>,
        /// Target audience: all (default), seats, or guests
        #[arg(long, default_value = "all")]
        audience: String,
        /// Severity level: info (default) or warn
        #[arg(long, default_value = "info")]
        level: String,
        /// Also show as a banner above chat (default: inbox only)
        #[arg(long)]
        banner: bool,
        /// Link to the deployment's changelog fragment (optional anchor, e.g. 2026-12-04)
        #[arg(long, num_args = 0..=1, default_missing_value = "")]
        changelog: Option<String>,
        /// Custom action button label (paired with --action-open)
        #[arg(long)]
        action_label: Option<String>,
        /// Custom action target (`changelog`, `changelog#<anchor>`, `/settings#...`, https://, or mailto:)
        #[arg(long)]
        action_open: Option<String>,
        /// Automatically expire this notification after this many days
        #[arg(long)]
        expires_days: Option<u32>,
        #[arg(long)]
        key_file: Option<PathBuf>,
    },
    /// List broadcast notifications (`GET /api/admin/notifications`)
    Notifications {
        #[arg(long)]
        key_file: Option<PathBuf>,
    },
    /// Retract a broadcast notification (`DELETE /api/admin/notifications/<id>`)
    Unnotify {
        id: String,
        #[arg(long)]
        key_file: Option<PathBuf>,
    },
    /// Credit an org's own ledger, which pays for what it owns (orgs pay
    /// out of band: a Stripe link, an invoice): its id (`org-…`, as `orgs`
    /// prints it), dollars, why, and --id, the invoice's or payment's
    /// reference, so a retry credits it once. Prints its balance then
    Credit {
        org: String,
        usd: f64,
        #[arg(long)]
        why: String,
        #[arg(long)]
        id: String,
        #[arg(long)]
        key_file: Option<PathBuf>,
    },
    /// An org's monthly budget: what its fragments may spend before their
    /// AI steps stop (zero until set). Once by --id
    Budget {
        org: String,
        usd: f64,
        #[arg(long)]
        id: Option<String>,
        #[arg(long)]
        key_file: Option<PathBuf>,
    },
    /// Name the person an org's credit is invoiced to (an email, or an
    /// npub), in its governance log. Once by --id
    Payer {
        org: String,
        person: String,
        #[arg(long)]
        id: Option<String>,
        #[arg(long)]
        key_file: Option<PathBuf>,
    },
    /// The finite.computer move's old agents (FIN-463), each by its old id:
    /// its state, whose it is, and staff's why. --withdrawn lists the
    /// will-not-move list alone: the moves staff withdrew
    Moves {
        #[arg(long)]
        withdrawn: bool,
        #[arg(long)]
        key_file: Option<PathBuf>,
    },
    /// Keep an old agent out of the move, saying why: never offered, never
    /// archived at the cutoff, whatever the roster says. An old id no
    /// roster has listed yet is kept out ahead of it
    Withdraw {
        old: String,
        #[arg(long)]
        why: String,
        #[arg(long)]
        key_file: Option<PathBuf>,
    },
    /// Take back staff's withdrawal of an old agent: offered again. One
    /// withdrawn ahead of any roster is forgotten; one the roster dropped
    /// stays withdrawn until a roster lists it
    Include {
        old: String,
        #[arg(long)]
        key_file: Option<PathBuf>,
    },
    /// A held move tried again from where it was held: a new attempt at
    /// its stage, or its retirement or (phase 2) its import again
    Retry {
        old: String,
        #[arg(long)]
        key_file: Option<PathBuf>,
    },
    /// The old agent started again, and the move offered again: a phase 1
    /// move asked, staging, importing, or held from one of those
    RestartOld {
        old: String,
        #[arg(long)]
        key_file: Option<PathBuf>,
    },
    /// A held move's old agent retired as migrated: the move done
    Retire {
        old: String,
        #[arg(long)]
        key_file: Option<PathBuf>,
    },
}

/// Pages of moves `fragment operator moves` reads at most (100 a page).
const MOVES_PAGES_MAX: usize = 100;

/// One move as `fragment operator moves` prints it.
fn move_line(m: &Value) -> String {
    let or_dash = |k: &str| m[k].as_str().filter(|v| !v.is_empty()).unwrap_or("-").to_string();
    let state = match m["reason"].as_str() {
        Some(reason) => format!("{} ({reason})", or_dash("state")),
        None => or_dash("state"),
    };
    let why = m["why"].as_str().map(|w| format!("  withdrawn by staff: {w}")).unwrap_or_default();
    format!("{}  {state}  {}  {}{why}", or_dash("old"), or_dash("workos_id"), or_dash("person"))
}

/// Staff's act on one move (`AdminAct`): the move after it, or null when
/// it is gone.
fn move_act(c: &api::Client, old: &str, op: &str, why: Option<String>) -> Result<Value> {
    if !fragment_proto::migrations::valid_old(old) {
        return Err(usage(format!("{old:?} is no old agent's id: 1 to 64 of A-Z, a-z, 0-9, _ and -")));
    }
    admin_answer(c, c.post_json(&format!("/api/admin/migrations/{old}"), &fragment_proto::migrations::AdminAct { op: op.into(), why })?)
}

/// An org's id as an operator names it: `org-…`, or its ledger's name
/// (`org:org-…`).
fn org_id(named: &str) -> Result<String> {
    let id = named.strip_prefix("org:").unwrap_or(named);
    match fragment_core::org::valid_org_id(id) {
        true => Ok(id.to_string()),
        false => Err(usage(format!("{named:?} is no org's id: org-<16 hex>, as `fragment operator orgs` prints it"))),
    }
}

/// An org's ledger, as an operator reads it, in one line.
fn org_ledger_line(c: &api::Client, org: &str) -> Result<String> {
    let v = admin_answer(c, c.get(&format!("/api/admin/orgs/{org}/ledger"))?)?;
    let m = |k: &str| v[k].as_i64().unwrap_or(0);
    Ok(format!("{org}: {} left, {} of its {} budget spent this month", dollars(m("balanceMicros")), dollars(m("spentMicros")), dollars(m("budgetMicros"))))
}

/// A seat's kind as the CLI takes it.
fn seat_kind(kind: &str) -> Result<&'static str> {
    match kind {
        "seat" => Ok("seat"),
        "always-on" | "seat_always_on" => Ok("seat_always_on"),
        other => Err(usage(format!("a seat's kind is seat or always-on, not {other:?}"))),
    }
}

/// The client an operator's command signs with: the operator key's file
/// (the flag, else FRAGMENT_OPERATOR_KEY_FILE), else this machine's key.
fn operator_client(host: &Option<String>, verbose: bool, key_file: Option<&std::path::Path>) -> Result<api::Client> {
    match operator::key_file(key_file, std::env::var(operator::KEY_FILE_ENV).ok()) {
        Some(file) => {
            let mut c = api::Client::new(&resolve_host(host, &load_config()), operator::read_key(&file)?);
            c.verbose = verbose;
            Ok(c)
        }
        None => require_client(host, verbose),
    }
}

/// The ids a wake's failure names (every one, and why, is on stderr).
const WAKE_NAMED_MAX: usize = 20;

/// What a SimpleX move does next from the step its record stands at
/// (`operator simplex-move`; the admin Worker says only the step).
fn simplex_next(step: &str) -> &'static str {
    match step {
        "" => "make its connector, hand its link over, connect its door",
        "making" => "make its connector by the name its record holds (one a stopped move made: --back first), hand its link over, connect its door",
        "made" => "hand its link over, connect its door",
        "imported" => "bind its connector and connect its door",
        "bound" => "connect its door",
        "connecting" => "wait for its door to link",
        "offered" => "nothing: its person keeps it, or starts a new chat, on its connector's setup page",
        "done" => "nothing: moved",
        _ => "a step this release does not know",
    }
}

/// An admin call's answer as JSON, or its refusal.
fn admin_answer(c: &api::Client, resp: api::Resp) -> Result<Value> {
    c.call_as::<Value>(resp)
}

/// A SimpleX move's `go` refused because its connector's name is taken:
/// made by a move that stopped. Its next step is the move's own, never
/// `name_taken`'s hint to remove the fragment (the move deletes nothing:
/// `--back` archives it).
fn stopped_making(e: anyhow::Error) -> anyhow::Error {
    match e.downcast_ref::<CodedError>() {
        Some(ce) if ce.code == Code::NameTaken => anyhow::Error::new(CodedError { code: Code::InvalidRequest, msg: format!("{}: its connector was made by a move that stopped: --back archives it, then --yes", ce.msg) }),
        _ => e,
    }
}

#[derive(Subcommand)]
enum LedgerCmd {
    /// Grant someone credit (the deployment's operators): an email, an
    /// identity (an npub), or `me` (an org's: `fragment operator credit`)
    Grant {
        who: String,
        usd: f64,
        /// Why, for whoever reads the ledger later
        #[arg(long)]
        why: String,
        /// The grant's id (again: the same grant, made once)
        #[arg(long)]
        id: Option<String>,
    },
}

/// Dollars, as the ledger's micro-dollars: positive, at most a cent's
/// millionth apart from what was typed.
fn micros_of(usd: f64) -> Result<i64> {
    if !usd.is_finite() || usd <= 0.0 || usd > 1e9 {
        return Err(usage("a positive number of dollars"));
    }
    Ok((usd * USD as f64).round() as i64)
}

/// What a standing stops, for people.
fn standing_text(s: &Standing) -> String {
    match s {
        Standing::Ok => "agents run, AI runs, fragments take writes".into(),
        Standing::AgentsStopped { why } => format!("agents and AI are stopped ({})", serde_json::to_value(why).unwrap_or_default().as_str().unwrap_or("")),
        Standing::ReadOnly { why } => format!("your fragments are read-only ({})", serde_json::to_value(why).unwrap_or_default().as_str().unwrap_or("")),
    }
}

#[derive(clap::Args)]
struct ScheduleAddArgs {
    /// The fragment (on an agent's computer, the agent's own unless named)
    fragment: Option<String>,
    /// When: five fields in UTC, minute hour day month weekday
    /// (weekdays by name: `mon-fri`), at most every 15 minutes:
    /// "0 * * * *" every hour, "30 8 * * mon-fri" weekdays at 08:30 UTC
    #[arg(long)]
    cron: String,
    /// The channel it appends to (one that takes posts)
    #[arg(long, requires = "record", conflicts_with_all = ["routine", "chat"])]
    channel: Option<String>,
    /// The record's body, as JSON (at most 4 KiB)
    #[arg(long, requires = "channel")]
    record: Option<String>,
    /// An agent's routine: what it is to do each time
    #[arg(long)]
    routine: Option<String>,
    /// An agent's routine: the chat it is done in, one the agent is in;
    /// none, its owner's home (where it reaches them as it fires)
    #[arg(long, requires = "routine", conflicts_with = "new_chat")]
    chat: Option<String>,
    /// An agent's routine: create a new dedicated chat with this title
    /// (with the agent added) so recurring runs stay out of your home chat
    #[arg(long, value_name = "TITLE", requires = "routine", conflicts_with = "chat")]
    new_chat: Option<String>,
    /// Optional pre-fire guard: target fragment name (<label>--<suffix>);
    /// omit to query this fragment itself
    #[arg(long = "when-target", alias = "when-fragment", requires_all = ["when_op", "when_field"])]
    when_fragment: Option<String>,
    /// Optional pre-fire guard: declared query operation name to check
    /// before firing (skips tick with zero wakeup when falsy)
    #[arg(long = "when-op", requires = "when_field")]
    when_op: Option<String>,
    /// Optional pre-fire guard: dotted JSON field path in the query answer
    /// (e.g. `pending` or `due`)
    #[arg(long = "when-field", requires = "when_op")]
    when_field: Option<String>,
    /// Optional pre-fire guard: JSON object input for the query (default `{}`)
    #[arg(long = "when-input", requires_all = ["when_op", "when_field"])]
    when_input: Option<String>,
}

#[derive(Subcommand)]
enum CommentCmd {
    /// List its open threads, each with the element it points at and its
    /// replies (`--all`: resolved ones too)
    List {
        app: String,
        #[arg(long)]
        all: bool,
    },
    /// Leave a comment on an element of a page, named by a CSS selector
    /// (none: the page as a whole), as a person picking it would
    Add {
        app: String,
        text: String,
        /// The element: a CSS selector that finds it on the page
        #[arg(long, default_value = "body")]
        on: String,
        /// The page's path, from its root
        #[arg(long, default_value = "/")]
        page: String,
    },
    /// Reply to a thread (its first comment's id)
    Reply { app: String, id: i64, text: String },
    /// Resolve a thread (an editor): what it asked for is done
    Resolve { app: String, id: i64 },
    /// Reopen a resolved thread (an editor)
    Reopen { app: String, id: i64 },
    /// Delete a comment (its author, or an editor); a thread's first
    /// comment takes its replies
    Rm { app: String, id: i64 },
}

/// The name a comment list gives someone: an email, an agent's title, or
/// the start of their npub.
fn comment_author(list: &fragment_proto::CommentList, id: &str) -> String {
    match list.authors.get(id) {
        Some(a) => a.email.clone().or_else(|| a.title.clone()).unwrap_or_else(|| id.chars().take(16).collect()),
        None => id.chars().take(16).collect(),
    }
}

/// `fragment comment list`: each thread, its element and its replies.
fn print_comments(list: &fragment_proto::CommentList, all: bool) {
    let firsts: Vec<&fragment_proto::Comment> = list.comments.iter().filter(|c| c.reply_to.is_none()).collect();
    let mut shown = 0;
    for (i, c) in firsts.iter().enumerate() {
        if c.resolved_at.is_some() && !all {
            continue;
        }
        shown += 1;
        let state = if c.resolved_at.is_some() { "resolved" } else { "open" };
        println!("#{} (pin {}) {state} · by {} · {}", c.id, i + 1, comment_author(list, &c.author), chrono_like(c.created_at.max(0) as u64 / 1000));
        if let Some(t) = &c.target {
            println!("  page:     {}", t.path);
            if t.viewport > 0 {
                println!("  element:  <{}> {}×{} on a page {} wide", t.tag, t.width, t.height, t.viewport);
            }
            if let (Some(x), Some(y), Some(w), Some(h)) = (t.at_x, t.at_y, t.at_w, t.at_h) {
                println!("  area:     within it, from {}% across and {}% down, {}% wide and {}% tall", x / 10, y / 10, w / 10, h / 10);
            }
            println!("  selector: {}", t.selector);
            if !t.text.is_empty() {
                println!("  text:     {:?}", t.text);
            }
            if !t.html.is_empty() {
                println!("  html:     {}", t.html);
            }
        }
        if let Some(live) = &c.live {
            println!("  left on deploy {}", live.chars().take(12).collect::<String>());
        }
        println!("  {}", c.text.replace('\n', "\n  "));
        for r in list.comments.iter().filter(|r| r.reply_to == Some(c.id)) {
            println!("  ↳ #{} {}: {}", r.id, comment_author(list, &r.author), r.text.replace('\n', "\n    "));
        }
        println!();
    }
    if shown == 0 {
        println!("{}", if all || firsts.is_empty() { "(no comments)" } else { "(no open comments; --all lists resolved ones)" });
    }
}

#[derive(Subcommand)]
enum ScheduleCmd {
    /// Add one: at each minute --cron names (UTC), the fragment appends
    /// --record to --channel, as itself; or, an agent's routine, it asks
    /// the agent --routine in --chat, as its owner (the record `{kind:
    /// "routine", text, chat}` on its `tasks`), or, with no --chat, in its
    /// owner's home: the chat where it reaches them as it fires (their
    /// SimpleX when they chose it). The same one added again is that one
    Add(Box<ScheduleAddArgs>),
    /// Edit one in place: change its cadence, routine text, target chat, or record
    Edit {
        /// [FRAGMENT] ID
        #[arg(num_args = 1..=2, value_names = ["FRAGMENT", "ID"], required = true)]
        args: Vec<String>,
        /// New cron expression (five fields in UTC, at most every 15 minutes)
        #[arg(long)]
        cron: Option<String>,
        /// New channel (for non-routine schedules)
        #[arg(long, conflicts_with_all = ["routine", "chat", "new_chat", "home"])]
        channel: Option<String>,
        /// New record body as JSON (for non-routine schedules)
        #[arg(long, conflicts_with_all = ["routine", "chat", "new_chat", "home"])]
        record: Option<String>,
        /// Updated routine instructions (keeps the existing chat unless --chat/--new-chat/--home is given)
        #[arg(long)]
        routine: Option<String>,
        /// Move a routine to this chat (bare label or full name)
        #[arg(long, conflicts_with_all = ["new_chat", "home"])]
        chat: Option<String>,
        /// Create a new dedicated chat with this title and move the routine there
        #[arg(long, value_name = "TITLE", conflicts_with_all = ["chat", "home"])]
        new_chat: Option<String>,
        /// Move a routine back to its owner's home chat (clears its pinned chat)
        #[arg(long)]
        home: bool,
    },
    /// List them: each one's id, schedule, channel and record
    List {
        /// The fragment (on an agent's computer, the agent's own unless named)
        fragment: Option<String>,
    },
    /// Trigger a scheduled record immediately between cron ticks
    Fire {
        /// [FRAGMENT] ID
        #[arg(num_args = 1..=2, value_names = ["FRAGMENT", "ID"], required = true)]
        args: Vec<String>,
        /// Bypass a `when` guard's field truthiness check (live access checks still apply)
        #[arg(long)]
        force: bool,
    },
    /// Remove one: it fires no more
    Rm {
        /// [FRAGMENT] ID
        #[arg(num_args = 1..=2, value_names = ["FRAGMENT", "ID"], required = true)]
        args: Vec<String>,
    },
    /// Pause one: it fires no more until resumed
    Pause {
        /// [FRAGMENT] ID
        #[arg(num_args = 1..=2, value_names = ["FRAGMENT", "ID"], required = true)]
        args: Vec<String>,
    },
    /// Resume one: from its next minute (none it missed)
    Resume {
        /// [FRAGMENT] ID
        #[arg(num_args = 1..=2, value_names = ["FRAGMENT", "ID"], required = true)]
        args: Vec<String>,
    },
}

/// The fragment `fragment schedule` acts on: the one named, else the agent
/// this CLI acts as on a computer (its own agent fragment).
fn schedule_fragment(agent: Option<&api::AgentMode>, named: Option<String>, verb: &str) -> Result<String> {
    named
        .or_else(|| agent.map(|m| m.agent.clone()))
        .ok_or_else(|| usage(format!("name the fragment: `fragment schedule {verb} my-app …` (on an agent's computer, the agent's own unless named)")))
}

/// `[FRAGMENT] X` (`fragment schedule rm|pause|resume`): the fragment
/// (`schedule_fragment`), and X.
fn fragment_and(agent: Option<&api::AgentMode>, mut args: Vec<String>, verb: &str) -> Result<(String, String)> {
    let last = args.pop().ok_or_else(|| usage(format!("fragment schedule {verb} needs a schedule's id")))?;
    if args.len() > 1 {
        return Err(usage(format!("fragment schedule {verb} takes a fragment and a schedule's id")));
    }
    Ok((schedule_fragment(agent, args.pop(), verb)?, last))
}

/// What `fragment schedule add` appends, and where: `--channel` and
/// `--record` as given, or an agent's routine (`--routine`, and `--chat`
/// or none: its owner's home's, read by its computer as it fires) on its
/// `tasks` (docs/chat-records.md).
fn scheduled_record(channel: Option<String>, record: Option<String>, routine: Option<String>, chat: Option<String>) -> Result<(String, Value)> {
    match (channel, record, routine, chat) {
        (Some(channel), Some(record), None, None) => {
            let record: Value = serde_json::from_str(&record).map_err(|e| usage(format!("--record is the record's body as JSON: {e}")))?;
            Ok((channel, record))
        }
        (None, None, Some(text), Some(chat)) => Ok(("tasks".to_string(), json!({ "kind": "routine", "text": text, "chat": chat }))),
        (None, None, Some(text), None) => Ok(("tasks".to_string(), json!({ "kind": "routine", "text": text }))),
        _ => Err(usage("say what to append: --channel <channel> --record '<json>', or an agent's --routine '<what to do>' [--chat <chat>]")),
    }
}

/// `fragment comment resolve|reopen APP ID`.
fn set_comment(c: &api::Client, j: bool, app: &str, id: i64, resolved: bool) -> Result<()> {
    let v: fragment_proto::Comment = c.call_as(c.put_json(&format!("/api/f/{app}/comments/{id}"), &fragment_proto::SetComment { resolved })?)?;
    json_exit(j, &v);
    println!("{} comment #{} on {app}", if resolved { "resolved" } else { "reopened" }, v.id);
    Ok(())
}

/// `fragment schedule pause|resume [FRAGMENT] ID`.
fn set_schedule(c: &api::Client, j: bool, args: Vec<String>, paused: bool) -> Result<()> {
    let (fragment, id) = fragment_and(c.agent(), args, if paused { "pause" } else { "resume" })?;
    let body = fragment_proto::SetSchedule { paused: Some(paused), ..Default::default() };
    let v = c.call(c.put_json(&format!("/api/f/{fragment}/schedules/{}", encode_q(&id)), &body)?)?;
    json_exit(j, &v);
    let s: fragment_proto::Schedule = serde_json::from_value(v["schedule"].clone()).map_err(|e| anyhow!("the platform's schedule: {e}"))?;
    print_schedule(&s);
    Ok(())
}

/// Derives a valid fragment label from a dedicated routine chat title.
fn routine_chat_label(title: &str) -> String {
    let mut slug = String::new();
    let mut prev_dash = true;
    for ch in title.chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !slug.is_empty() {
            slug.push('-');
            prev_dash = true;
        }
        if slug.len() >= 28 {
            break;
        }
    }
    let trimmed = slug.trim_matches('-').to_string();
    if trimmed.is_empty() { "routine".to_string() } else { trimmed }
}

/// Creates a dedicated private chat fragment titled `title` with `agent_fragment`'s
/// identity already added as editor, returning its full fragment name.
fn create_routine_chat(c: &api::Client, agent_fragment: &str, title: &str) -> Result<String> {
    let title = title.trim();
    if title.is_empty() {
        return Err(usage("--new-chat needs a non-empty title"));
    }
    let status: FragmentStatus = c.call_as(c.get(&format!("/api/f/{agent_fragment}/status"))?)?;
    let label = routine_chat_label(title);
    let req = fragment_proto::CreateFragment {
        name: String::new(),
        label: Some(label),
        visibility: Some(Visibility::Members),
        template: Some("chat".into()),
        title: Some(title.to_string()),
        agent: Some(status.npub),
    };
    let created: Created = c.call_as(c.post_json("/api/fragments", &req)?)?;
    Ok(created.name)
}

/// A schedule as `fragment schedule` prints it.
fn print_schedule(s: &fragment_proto::Schedule) {
    let when = match s.next_at {
        Some(at) => format!("next {}", chrono_like(at.max(0) as u64 / 1000)),
        None => "paused".to_string(),
    };
    println!("#{}\t{}\ton {}\t{when}", s.id, s.said, s.channel);
    if let Some(ref g) = s.when {
        let target = g.fragment.as_deref().unwrap_or("(self)");
        println!("  when {target}/{}.{}", g.op, g.field);
    }
    println!("  {}", s.record.to_string().chars().take(200).collect::<String>());
}

#[derive(Subcommand)]
enum GardenerCmd {
    /// Show a brain's Gardener cadence, designated agent, digest chat, live
    /// health (`FIN-720`), last gardened time/summary, and pending count
    Status {
        /// Brain fragment name or label
        brain: String,
    },
    /// Configure or reassign a brain's designated Gardener
    Set {
        /// Brain fragment name or label
        brain: String,
        /// Schedule cadence: off, hourly, daily, or weekly
        #[arg(long, value_parser = ["off", "hourly", "daily", "weekly"])]
        cadence: Option<String>,
        /// Designated Gardener agent fragment name or label (defaults to your primary agent when enabling)
        #[arg(long)]
        agent: Option<String>,
        /// Post a concise digest into this chat fragment after gardening
        #[arg(long = "digest-chat", conflicts_with = "quiet")]
        digest_chat: Option<String>,
        /// Keep gardening quiet (wiki-only updates, no chat digest)
        #[arg(long)]
        quiet: bool,
    },
    /// Trigger the brain's Gardener immediately ("Garden now")
    Run {
        /// Brain fragment name or label
        brain: String,
        /// Run even when pending == 0 (live membership checks still apply)
        #[arg(long)]
        force: bool,
    },
}

#[derive(Subcommand)]
enum KeysCmd {
    /// Your identity's keys (the same as `fragment whoami`)
    List,
    /// Make a new key, add it to you (proving you hold it), switch this
    /// machine to it, and revoke the old one
    Rotate,
    /// Revoke one of your keys (never the last)
    Revoke { npub: String },
}

#[derive(Subcommand)]
enum BlobCmd {
    /// Upload a file as a blob (editors; typed by its extension); prints
    /// its sha256. A blob nothing names is deleted after a week
    Put {
        name: String,
        file: PathBuf,
    },
}

#[derive(Subcommand)]
enum MembersCmd {
    /// List members and their roles
    List { name: String },
    /// Add a member (the owner, or their agent for them): a person and
    /// their agents, by email; or one of its owner's own agents, by npub,
    /// at once. An email is mailed an invite, and its person (and their
    /// agents) are in once they accept it, signed in as it (`invite list`
    /// shows it waiting). Anyone else by npub is refused: invite them by
    /// email. Someone in already is refused: `members role` changes a role
    Add {
        name: String,
        /// an email, or an identity or key (an npub, or 64 hex)
        who: String,
        /// viewer | editor
        #[arg(long, default_value = "viewer")]
        role: String,
    },
    /// Change a member's role (the owner, or their agent for them): an
    /// email, or an npub
    Role {
        name: String,
        who: String,
        /// viewer | editor
        role: String,
    },
    /// Remove a member (the owner, or their agent for them): an email, or an npub
    Rm { name: String, who: String },
    /// Leave a fragment you are a member of
    Leave { name: String },
}

#[derive(Subcommand)]
enum InvitesCmd {
    /// Accept one (its name, or its label): you are a member at its role,
    /// and it is in your list (an agent's: its owner is, and its owner's list)
    Accept { name: String },
    /// Decline one: it waits no more
    Decline { name: String },
}

#[derive(Subcommand)]
enum OwnerCmd {
    /// Show the owner and any pending offer
    Show { name: String },
    /// Move your app to your org or give an org app to someone by email
    Move {
        name: String,
        /// Move to your org
        #[arg(long, conflicts_with = "to", required_unless_present = "to")]
        org: bool,
        /// Give to this person
        #[arg(long, value_name = "EMAIL")]
        to: Option<String>,
    },
    /// Withdraw a pending offer
    Withdraw { name: String },
}

#[derive(Subcommand)]
enum MovesCmd {
    /// Accept an app for yourself or your org
    Accept { offer: String },
    /// Decline an offer
    Decline { offer: String },
}

#[derive(Subcommand)]
enum InviteCmd {
    /// List the invites waiting (the owner, or their agent for them)
    List { name: String },
    /// Revoke the invite waiting on an email (the owner, or their agent for them)
    Revoke { name: String, email: String },
}

#[derive(Subcommand)]
enum WaitingCmd {
    /// Answer a wait on you with one of its answers, or `dismissed`. Only
    /// the person it asks can answer it, themselves: never their agent
    Answer {
        name: String,
        channel: String,
        seq: i64,
        /// One of the answers `fragment waiting` lists for it
        answer: String,
    },
}

#[derive(Subcommand)]
enum SecretCmd {
    /// Set a secret and the hosts it may go to, over https. The value is
    /// read from the environment variable of the same name, else stdin,
    /// never the command line (`ps` and shell history keep it). Changing
    /// its hosts sets its value again
    Set {
        name: String,
        key: String,
        /// A host the secret may be sent to (repeat for more), as a URL
        /// names it: `api.example.com`, no scheme, port, or path. (Not
        /// `--host`: that names the fragment host)
        #[arg(long = "to", required = true, value_name = "HOST")]
        hosts: Vec<String>,
    },
    List { name: String },
    Rm { name: String, key: String },
}

#[derive(Subcommand)]
enum GrantCmd {
    /// Grant source fragment `name` permission to call `op` on `target` via
    /// `job.invoke` (owner in person only; the source app members only)
    Add { name: String, target: String, op: String },
    /// List cross-fragment call grants held by `name`
    List { name: String },
    /// Revoke `name`'s grant to call `op` on `target` (owner in person only)
    Rm { name: String, target: String, op: String },
}

#[derive(Subcommand)]
enum VaultCmd {
    /// Set a secret, whole: its value (from a hidden prompt, or stdin),
    /// the agents and apps that may use it, the hosts it may go to, and
    /// where it goes on an agent's request (`Authorization: Bearer` unless
    /// named; an app's code places it itself). With `--keep-value`, all but
    /// its value: one already in your Vault goes where this says, its value
    /// kept
    Set {
        #[arg(value_parser = vault_name)]
        name: String,
        /// An agent that may use it, by its fragment's name (repeat for more)
        #[arg(long = "agent", required_unless_present_any = ["apps", "connection"], conflicts_with = "connection", value_name = "AGENT")]
        agents: Vec<String>,
        /// An app of yours that may use it, as `<fragment>=<KEY>`: its code
        /// fills it as `{{KEY}}` where it holds no secret of its own by that
        /// name (repeat for more)
        #[arg(long = "app", value_name = "APP=KEY", value_parser = app_use)]
        apps: Vec<fragment_proto::vault::AppUse>,
        /// Lend one of your connected accounts (e.g. `google`, `linear`) to
        /// `--app` instead of saving a pasted secret value; its provider's
        /// catalog row sets the allowed hosts and placements
        #[arg(long, value_name = "PROVIDER", requires = "apps", conflicts_with_all = ["agents", "hosts", "header", "format", "query", "basic", "sign", "keep_value"])]
        connection: Option<String>,
        /// Connected account id for a multi-account `--connection` provider
        /// (its `id` in `GET /api/connections`)
        #[arg(long, value_name = "ACCOUNT_ID", requires = "connection")]
        account: Option<String>,
        /// A host it may be sent to (repeat for more): `api.example.com`,
        /// no scheme, port, or path. None: kept, and sent nowhere
        #[arg(long = "to", value_name = "HOST")]
        hosts: Vec<String>,
        /// In this header, as `--format` says (`{}` the value)
        #[arg(long, conflicts_with_all = ["query", "basic", "sign"])]
        header: Option<String>,
        #[arg(long, requires = "header")]
        format: Option<String>,
        /// In this query parameter
        #[arg(long, conflicts_with_all = ["basic", "sign"])]
        query: Option<String>,
        /// As basic auth's `user` or `password`
        #[arg(long, value_parser = ["user", "password"], conflicts_with = "sign")]
        basic: Option<String>,
        /// A Nostr key (64 hex) that signs each request (`nip98`), never sent
        #[arg(long, value_parser = ["nip98"])]
        sign: Option<String>,
        /// Read no value: keep the one this secret holds, and set only its
        /// agents, hosts and place (all of them, as for a new one). A
        /// signing key stays one: going between `--sign` and any other
        /// place needs a value
        #[arg(long)]
        keep_value: bool,
    },
    /// Your secrets, by name: never a value. As an agent on a computer: the
    /// keys you may use now, each by the name to ask for it by, with its
    /// hosts and whose it is, never a value or a stand-in
    List,
    Rm {
        #[arg(value_parser = vault_name)]
        name: String,
    },
    /// As an agent on a computer: ask your person for a secret. One `fragment
    /// vault list` shows you hold, toward every host you name, needs no
    /// card: its stand-in is printed at once. Otherwise they get a card on
    /// their screen (a link only for Telegram, SimpleX) with a masked field
    /// for a new secret, or for one they already keep Allow, Replace (a new
    /// value) and Decline (ask by its name to add a host); you never see
    /// the value. If a provider refused the one they keep, ask again with
    /// `--replace`. A key their org lets your agents use is given at once,
    /// with no card
    /// Waits for their answer (at most 10 minutes) unless `--no-wait` is
    /// given, then prints the stand-in to send in its place, toward the
    /// hosts it works with
    Ask {
        #[arg(value_parser = vault_name)]
        name: String,
        /// Why you need it, in one line: the card shows it
        #[arg(long, required = true)]
        why: String,
        /// A host it would go to (repeat per host its API uses):
        /// `api.example.com`, no scheme, port, or path. None: kept, and
        /// sent nowhere
        #[arg(long = "to", value_name = "HOST")]
        hosts: Vec<String>,
        /// Return immediately after creating the ask, printing its id and
        /// link (for Telegram, SimpleX: never Finite's own chat, which
        /// shows the card); wait later with `fragment vault wait <id>`
        #[arg(long)]
        no_wait: bool,
        /// Ask them to replace the value they keep (its provider refused
        /// it, say): the card leads with a field for the new one. For a
        /// name they don't keep yet, the same as any ask
        #[arg(long)]
        replace: bool,
    },
    /// As an agent on a computer: wait for a Vault ask you created with
    /// `fragment vault ask --no-wait` until your person answers or it
    /// expires, then print the stand-in
    Wait {
        #[arg(value_parser = vault_ask_id)]
        id: String,
    },
}

/// How often `fragment vault ask` / `wait` reads how its ask stands.
const ASK_POLL: std::time::Duration = std::time::Duration::from_secs(2);

/// `fragment vault ask`: the ask made, and unless `--no-wait`, followed
/// until it ends (`finish_vault_ask`).
fn vault_ask(c: &api::Client, j: bool, ask: fragment_proto::vault::AskSecret, no_wait: bool) -> Result<()> {
    use fragment_proto::vault::SecretAsk;
    let Some(me) = c.agent().map(|m| m.agent.clone()) else {
        return Err(usage("an agent on a computer asks its person for a secret: your own you set with `fragment vault set`"));
    };
    // one it holds already, toward every host it names, is no ask: its
    // person's card would change nothing. One asked to be replaced is
    // theirs to answer, and a view not read asks, as before
    let view = if ask.replace { None } else { GuestView::read(c).ok() };
    if let Some(held) = view.and_then(|v| v.holds(&me, &ask)) {
        json_exit(j, &json!({ "held": true, "placeholder": held.placeholder, "hosts": held.hosts }));
        println!("you hold {} already: send {} in its place, toward {}. You never see the secret itself", held.provider, held.placeholder, held.hosts.join(", "));
        return Ok(());
    }
    let at: SecretAsk = c.call_as(c.post_json("/api/vault/asks", &ask)?)?;
    match ask_waiting_said(&at, no_wait) {
        Some(said) if no_wait => {
            json_exit(j, &json!({ "ask": at }));
            println!("{said}");
            return Ok(());
        }
        Some(said) if !j => eprintln!("{said}"),
        _ => {}
    }
    finish_vault_ask(c, &me, j, at)
}

/// What `fragment vault ask` tells its agent of an ask on its person's
/// card: with `--no-wait`, its link and how to wait for it; else that it
/// waits. None for one answered as it was made (their org's key gives it,
/// FIN-1299): no card to send them or wait on, its stand-in printed as
/// after a Save.
fn ask_waiting_said(at: &fragment_proto::vault::SecretAsk, no_wait: bool) -> Option<String> {
    if at.state != fragment_proto::vault::AskState::Waiting {
        return None;
    }
    Some(match no_wait {
        true => format!(
            "asked your person for {} (id: {}): its card is on their screen in Finite\nonly over Telegram or SimpleX, send them its link: {}\nwait for their answer with: fragment vault wait {}",
            at.name, at.id, at.url, at.id
        ),
        false => format!("asked your person for {}: its card is on their screen in Finite; waiting for their answer (at most 10 minutes)\nonly over Telegram or SimpleX, send them its link: {}", at.name, at.url),
    })
}

/// `fragment vault wait <id>`: poll an existing ask until it ends, then
/// fetch this agent's stand-in if saved.
fn vault_wait(c: &api::Client, j: bool, id: &str) -> Result<()> {
    use fragment_proto::vault::SecretAsk;
    let Some(me) = c.agent().map(|m| m.agent.clone()) else {
        return Err(usage("an agent on a computer waits on its own Vault ask"));
    };
    let at: SecretAsk = c.call_as(c.get(&format!("/api/vault/asks/{id}"))?)?;
    finish_vault_ask(c, &me, j, at)
}

/// Follows `at` until it leaves `waiting`, and, saved, reads the stand-in
/// this agent's computer gives it (`GET /api/computer`, which also has its
/// egress catch the new hosts). Every ending is an answer: `--json` says
/// which; otherwise one not saved exits 1, saying why.
fn finish_vault_ask(c: &api::Client, me: &str, j: bool, mut at: fragment_proto::vault::SecretAsk) -> Result<()> {
    use fragment_proto::vault::AskState;
    let name = at.name.clone();
    // the platform ends it in ten minutes; this stops reading a minute
    // after, whatever it says
    let reads = (fragment_core::vault::ASK_TTL_MS as u128 + 60_000) / ASK_POLL.as_millis();
    for _ in 0..reads {
        if at.state != AskState::Waiting {
            break;
        }
        std::thread::sleep(ASK_POLL);
        at = c.call_as(c.get(&format!("/api/vault/asks/{}", at.id))?)?;
    }
    let given = match at.state {
        AskState::Saved => GuestView::read(c).context("reading this computer's view for the stand-in")?.vault_keys(me).into_iter().find(|k| k.provider == name),
        _ => None,
    };
    json_exit(j, &json!({ "ask": at, "placeholder": given.as_ref().map(|g| &g.placeholder), "hosts": given.as_ref().map(|g| &g.hosts) }));
    match (at.state, given) {
        (AskState::Saved, Some(g)) => println!("{name} is ready: send {} in its place, toward {}. You never see the secret itself", g.placeholder, g.hosts.join(", ")),
        (AskState::Saved, None) => println!("{name} is kept, but may go to no host yet: ask your person where it should go"),
        (AskState::Declined, _) => return Err(anyhow::Error::new(api::CodedError { code: api::Code::Forbidden, msg: format!("your person declined {name}") })),
        _ => return Err(anyhow::Error::new(api::CodedError { code: api::Code::Conflict, msg: format!("no answer for {name}: nobody answered its card in 10 minutes, or a newer ask by the same name replaced it. Ask your person in chat before asking again, and ask by the same name") })),
    }
    Ok(())
}

/// This computer's view, as its guest reads it (`GET /api/computer`), as
/// much as an agent's Vault commands read of it: its agents' credentials
/// (`fragment_proto::computer::AgentCredential`).
#[derive(serde::Deserialize)]
struct GuestView {
    agents: Vec<GuestAgent>,
    /// Its owner's Vault (or their connections) did not answer as it was
    /// made: its credentials may be short of what its agents hold.
    #[serde(default)]
    partial: bool,
}

#[derive(serde::Deserialize)]
struct GuestAgent {
    fragment: String,
    #[serde(default)]
    credentials: Vec<GuestCredential>,
}

#[derive(serde::Deserialize)]
struct GuestCredential {
    provider: String,
    kind: String,
    #[serde(default)]
    env: Vec<String>,
    placeholder: String,
    #[serde(default)]
    hosts: Vec<String>,
    /// The org whose Vault gives it (FIN-1299), by its name; none, its
    /// person's own.
    #[serde(default)]
    org: Option<String>,
}

impl GuestView {
    fn read(c: &api::Client) -> Result<GuestView> {
        c.call_as(c.get("/api/computer")?)
    }

    /// The Vault secrets `me` may use now, as its view lists them: each an
    /// own key with no environment variable (a catalog's names at least one:
    /// `fragment_core::catalog`).
    fn vault_keys(self, me: &str) -> Vec<GuestCredential> {
        let mine = self.agents.into_iter().find(|a| a.fragment == me);
        mine.map(|a| a.credentials.into_iter().filter(|c| c.kind == "own" && c.env.is_empty()).collect()).unwrap_or_default()
    }

    /// The Vault secret `ask` names, when `me` holds it toward every host
    /// it names: what a card would only give again. None for one asked to
    /// be replaced, which is its person's to answer, and from a view made
    /// while a Vault did not answer, which may lend another of that name
    /// than the one its egress fills (an org's, which their own shadows).
    fn holds(self, me: &str, ask: &fragment_proto::vault::AskSecret) -> Option<GuestCredential> {
        if ask.replace || self.partial {
            return None;
        }
        self.vault_keys(me).into_iter().find(|k| k.provider == ask.name && ask.hosts.iter().all(|h| k.hosts.contains(h)))
    }
}

/// One key `fragment vault list` shows an agent: the name it asks for it
/// by, where it goes, and whose (an org's name, or none: its person's own).
/// Never a value or a stand-in.
#[derive(Serialize, Debug, PartialEq)]
struct UsableKey {
    name: String,
    hosts: Vec<String>,
    org: Option<String>,
}

/// `fragment vault list`, as an agent on a computer: the Vault secrets it
/// may use now (`usable_keys`), never a value or a stand-in.
fn vault_list_usable(c: &api::Client, j: bool) -> Result<()> {
    let Some(me) = c.agent().map(|m| m.agent.clone()) else {
        return Err(usage("an agent on a computer lists the keys it may use"));
    };
    let view = GuestView::read(c).context("reading this computer's view")?;
    let partial = view.partial;
    let keys = usable_keys(view, &me);
    json_exit(j, &json!({ "secrets": keys, "partial": partial }));
    println!("{}", usable_said(&keys, partial));
    Ok(())
}

/// The Vault secrets `me` may use now, read from its computer's view,
/// which lists them as it hands them out: each one bound to it with a
/// host, so one removed, or parked, is gone at the next read.
fn usable_keys(view: GuestView, me: &str) -> Vec<UsableKey> {
    view.vault_keys(me).into_iter().map(|k| UsableKey { name: k.provider, hosts: k.hosts, org: k.org }).collect()
}

/// What `fragment vault list` prints an agent: a line a key, then how to
/// use one; with none, how to ask for one. A view made while its person's
/// Vault did not answer (`partial`) may be short, and says so, never
/// that they gave none.
fn usable_said(keys: &[UsableKey], partial: bool) -> String {
    const ASK: &str = "fragment vault ask <name> --why \"…\" --to <host>";
    const SHORT: &str = "some may be missing: your person's Vault did not answer just now. Run it again in a minute";
    if keys.is_empty() {
        return match partial {
            true => format!("none listed, and {SHORT}"),
            false => format!("no keys yet: your person has given you none to use. Ask them for one with {ASK}"),
        };
    }
    let mut said: Vec<String> = keys
        .iter()
        .map(|k| {
            let whose = k.org.as_ref().map_or_else(|| "your person's".to_string(), |org| format!("{org}'s, your person's org"));
            format!("{}  {}  {whose}", k.name, k.hosts.join(" "))
        })
        .collect();
    said.push(format!("use one by its exact name: {ASK} prints its stand-in at once, toward the hosts listed"));
    if partial {
        said.push(SHORT.to_string());
    }
    said.join("\n")
}

/// A Vault ask's id: 32 lower-case hex, checked before it goes into a path.
fn vault_ask_id(id: &str) -> Result<String, String> {
    match fragment_core::vault::ask_id_ok(id) {
        true => Ok(id.to_string()),
        false => Err(format!("{id:?} is not a Vault ask id (32 lower-case hex characters)")),
    }
}

#[derive(Subcommand)]
#[allow(clippy::large_enum_variant)]
enum ConnectionCmd {
    /// List the connected accounts this agent may use for a multi-account
    /// provider (email, nickname, default, access, scopes — never tokens).
    Accounts {
        /// The connection's name, as Settings' Connections lists it (e.g. google)
        provider: String,
    },
    /// Call the connected service's API: the service's placeholder is
    /// found in the environment and sent as a bearer token, which the
    /// computer swaps for a short-lived one on the way to that service's
    /// own hosts. Prints the answer's body; a refusal is one line of JSON
    /// on stderr ({error, status, message, hint, body}, `body` what the
    /// service answered, as it came) and exit 1. A redirect is followed,
    /// the token never to another host. `fragment connection call linear
    /// POST https://api.linear.app/graphql --query 'query { viewer { name }
    /// }'`
    Call {
        /// The connection's name, as Settings' Connections lists it (linear, google)
        provider: String,
        /// GET, POST, PUT, PATCH, DELETE or HEAD
        method: String,
        /// The whole address, on one of the service's own hosts
        url: String,
        /// A query parameter, name=value, encoded for you (repeat it)
        #[arg(long = "param", value_name = "NAME=VALUE")]
        params: Vec<String>,
        /// The body: JSON as written, @<file>, or - for stdin
        #[arg(long)]
        body: Option<String>,
        /// The body's type, when it is not JSON
        #[arg(long)]
        content_type: Option<String>,
        /// A GraphQL document: sent as {query, variables}, and an answer
        /// that names errors is a refusal (graphql_errors)
        #[arg(long)]
        query: Option<String>,
        /// The GraphQL document's variables, a JSON object
        #[arg(long)]
        variables: Option<String>,
        /// A header, "Name: value" (repeat it); never Authorization
        #[arg(long = "header", value_name = "NAME: VALUE")]
        headers: Vec<String>,
        /// Save the answer's body to this file, whole or not at all, and
        /// print where (a download, or an answer too long to read at once)
        #[arg(long)]
        out: Option<PathBuf>,
        /// Read the token from this environment variable instead (off a
        /// computer: any token of the service's)
        #[arg(long)]
        env: Option<String>,
        /// Target a specific connected account by email, nickname, or id
        /// when this agent has access to several accounts for `provider`
        #[arg(long)]
        account: Option<String>,
        /// Seconds the call may take (default 120; a large file takes more)
        #[arg(long)]
        timeout: Option<u64>,
    },
}

/// A Vault secret's name, of its form (`fragment_core::vault::name_form`)
/// before it goes in any URL: none chooses another route (`../…`).
fn vault_name(name: &str) -> Result<String, String> {
    fragment_core::vault::name_form(name).map(|()| name.to_string()).map_err(|e| e.to_string())
}

/// An app's use of a Vault secret, as `--app <fragment>=<KEY>` names it.
fn app_use(given: &str) -> Result<fragment_proto::vault::AppUse, String> {
    let (app, key) = given.split_once('=').ok_or_else(|| format!("{given:?}: an app is <fragment>=<KEY>, KEY the name its code fills"))?;
    Ok(fragment_proto::vault::AppUse { app: app.to_string(), key: key.to_string() })
}

/// A Vault secret's value: from a hidden prompt at a terminal, else stdin
/// whole, its line end trimmed. Never argv or the environment, which `ps`,
/// shell history and child processes keep.
fn vault_value(name: &str) -> Result<String> {
    let value = if std::io::stdin().is_terminal() {
        rpassword::prompt_password(format!("value for {name} (hidden): ")).context("reading the value from the terminal")?
    } else {
        let mut buf = String::new();
        std::io::stdin().read_to_string(&mut buf)?;
        buf.trim_end_matches(['\r', '\n']).to_string()
    };
    if value.is_empty() {
        return Err(usage(format!("empty value for {name}: type it at the prompt, or pipe it on stdin")));
    }
    Ok(value)
}

/// Whether what was typed at `fragment rm`'s prompt is the fragment's name
/// in full (its line end and spaces aside): anything else deletes nothing.
fn rm_confirmed(name: &str, typed: &str) -> bool {
    typed.trim() == name
}

/// `PUT /api/fragments/{name}/archived`: the caller's own view of it.
fn set_archived(c: &api::Client, name: &str, archived: bool) -> Result<fragment_proto::Archived> {
    let name = c.fragment(name)?;
    c.call_as(c.put_json(&format!("/api/fragments/{name}/archived"), &fragment_proto::SetArchived { archived })?)
}

/// Where `fragment inbox` reads its token, before stdin.
const INBOX_TOKEN_ENV: &str = "FRAGMENT_INBOX_TOKEN";
/// The header the inbox reads its token from (cell/src/fragment.rs).
const INBOX_TOKEN_HEADER: &str = "x-fragment-inbox-token";

/// A secret the CLI is handed: the environment variable `var`, else
/// stdin, trimmed. Never argv, which `ps` and shell history keep.
fn from_env_or_stdin(var: &str, what: &str) -> Result<String> {
    let value = match std::env::var(var) {
        Ok(v) if !v.is_empty() => v,
        _ => {
            eprint!("{what} ({var} is unset; reading stdin): ");
            let mut buf = String::new();
            std::io::stdin().read_to_string(&mut buf)?;
            buf.trim().to_string()
        }
    };
    if value.is_empty() {
        return Err(usage(format!("empty {what}: set {var} or pipe it on stdin")));
    }
    Ok(value)
}

struct Config {
    host: Option<String>,
    secret_key: Option<String>,
}

fn config_path() -> PathBuf {
    dirs::config_dir().unwrap_or_else(|| PathBuf::from(".")).join("fragment").join("config.json")
}

/// Writes a secret into its own file, readable by its owner only (0600).
fn write_secret_file(path: &Path, secret: &str) -> Result<()> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir)?;
    }
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        let mut f = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(path)?;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
        writeln!(f, "{secret}")?;
    }
    #[cfg(not(unix))]
    std::fs::write(path, format!("{secret}\n"))?;
    Ok(())
}

/// Sets one key of the config, keeping the others; the file holds the
/// secret key, so it stays 0600.
fn save_config(key: &str, value: &str) -> Result<PathBuf> {
    let p = config_path();
    let mut obj: Value = std::fs::read(&p).ok().and_then(|b| serde_json::from_slice(&b).ok()).filter(Value::is_object).unwrap_or(json!({}));
    obj[key] = json!(value);
    write_secret_file(&p, &serde_json::to_string_pretty(&obj)?)?;
    Ok(p)
}

fn print_identity(v: &IdentityView, this_key: &str) {
    println!("identity: {} ({})", v.id, v.kind.as_str());
    if let Some(email) = &v.email {
        println!("email: {email}");
    }
    for k in &v.keys {
        let state = match (k.npub == this_key, k.revoked_at) {
            (true, _) => "this key",
            (false, None) => "active",
            (false, Some(_)) => "revoked",
        };
        // a place's key names its place (docs/api.md, Places); a connection's
        // (an MCP client's), what it is and whether it changes things
        match (&k.place, &k.label, k.writes) {
            (Some(place), _, _) => println!("  {}  {state}  {place}", k.npub),
            (None, Some(label), Some(true)) => println!("  {}  {state}  {label}, reads and changes", k.npub),
            (None, Some(label), _) => println!("  {}  {state}  {label}, reads", k.npub),
            (None, None, _) => println!("  {}  {state}", k.npub),
        }
    }
    for a in &v.agents {
        println!("  agent {a}");
    }
}

fn load_config() -> Config {
    let v: Value = std::fs::read(config_path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or(json!({}));
    let text = |k: &str| v[k].as_str().map(str::to_string);
    Config { host: text("host"), secret_key: text("secret_key") }
}

fn resolve_host(cli_host: &Option<String>, cfg: &Config) -> String {
    host_of(cli_host, std::env::var("FRAGMENT_HOST").ok(), cfg)
}

/// The host: `--host`, else `FRAGMENT_HOST`, else the config's (the one
/// `fragment login` last reached, or `fragment host` set), else
/// production's.
fn host_of(cli_host: &Option<String>, env_host: Option<String>, cfg: &Config) -> String {
    cli_host.clone().or(env_host).or_else(|| cfg.host.clone()).unwrap_or_else(|| DEFAULT_HOST.to_string())
}

/// An agent doc as this CLI prints it, its blanks filled with its host
/// (an agent's too: the platform's, never its computer's internal API,
/// which no person opens).
fn agent_doc(text: &str, cli_host: &Option<String>) -> String {
    fragment_templates::agent_doc(text, resolve_host(cli_host, &load_config()).trim_end_matches('/'), fragment_templates::ANY_FRAGMENT)
}

/// The agent mode, inside a computer (docs/computers.md, cli/GUIDE.md "As an
/// agent"): `FRAGMENT_AS_AGENT` names the agent fragment the computer's
/// egress signs each request as, and `FRAGMENT_FOR` the person it acts for.
/// Neither set: this machine's key signs, as ever.
/// A create of what a command names: a name in full as it is, or a label
/// the platform names (decision 47: `todo` makes `todo--k3x9`).
fn to_create(name: &str) -> fragment_proto::CreateFragment {
    let full = fragment_proto::valid_fragment_name(name);
    fragment_proto::CreateFragment {
        name: if full { name.to_string() } else { String::new() },
        label: (!full).then(|| name.to_string()),
        visibility: None,
        template: None,
        title: None,
        agent: None,
    }
}

fn agent_mode() -> Result<Option<api::AgentMode>> {
    agent_mode_of(std::env::var("FRAGMENT_AS_AGENT").ok(), std::env::var("FRAGMENT_FOR").ok())
}

fn agent_mode_of(agent: Option<String>, acting_for: Option<String>) -> Result<Option<api::AgentMode>> {
    let set = |v: Option<String>| v.map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
    let (agent, acting_for) = (set(agent), set(acting_for));
    let Some(agent) = agent else {
        return match acting_for {
            Some(_) => Err(usage("FRAGMENT_FOR names whom an agent acts for: set FRAGMENT_AS_AGENT too")),
            None => Ok(None),
        };
    };
    if !fragment_proto::valid_fragment_name(&agent) {
        return Err(usage(format!("FRAGMENT_AS_AGENT names an agent fragment (<label>--<suffix>), not {agent:?}")));
    }
    // an identity as the platform names one (an npub: the platform checks
    // it exactly, and only an agent's owner is honored)
    let identity = |s: &str| s.strip_prefix("npub1").is_some_and(|rest| (1..=96).contains(&rest.len()) && rest.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit()));
    if let Some(who) = &acting_for {
        if !identity(who) {
            return Err(usage(format!("FRAGMENT_FOR names an identity (an npub), not {who:?}")));
        }
    }
    Ok(Some(api::AgentMode { agent, acting_for }))
}

/// Where an agent reaches the platform: `--host`, else `FRAGMENT_HOST`, else
/// the computer's `FRAGMENT_API`. Never the config's host or the default:
/// an agent's requests carry no signature until its computer's egress
/// signs them, so they mean nothing anywhere else.
fn agent_host(cli_host: &Option<String>, fragment_host: Option<String>, fragment_api: Option<String>) -> Result<String> {
    let set = |v: Option<String>| v.map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
    set(cli_host.clone())
        .or_else(|| set(fragment_host))
        .or_else(|| set(fragment_api))
        .ok_or_else(|| usage("an agent reaches the platform through its computer's API: set FRAGMENT_HOST (or FRAGMENT_API) to it, e.g. http://api.fragment.internal"))
}

/// The platform's origin for a link a person opens (a join page, a webhook):
/// the one the fragment's status names, else the host this CLI calls (an
/// older host's status names none). From inside a computer the host is its
/// internal API, which no person can open.
fn platform_of(c: &api::Client, status: &FragmentStatus) -> String {
    let named = status.urls.platform.trim_end_matches('/');
    if named.is_empty() { c.host.clone() } else { named.to_string() }
}

/// Where an outside sender sends a fragment's webhooks: the origin the
/// status names for them (a self-hosted box's public inbox, the one route
/// it opens to the internet), else the platform's (`platform_of`).
fn inbox_of(c: &api::Client, status: &FragmentStatus) -> String {
    match status.urls.inbox.as_deref().map(|u| u.trim_end_matches('/')).filter(|u| !u.is_empty()) {
        Some(named) => named.to_string(),
        None => platform_of(c, status),
    }
}

fn require_client(cli_host: &Option<String>, verbose: bool) -> Result<api::Client> {
    if let Some(mode) = agent_mode()? {
        let host = agent_host(cli_host, std::env::var("FRAGMENT_HOST").ok(), std::env::var("FRAGMENT_API").ok())?;
        let mut c = api::Client::new(&host, api::Signer::Agent(mode));
        c.verbose = verbose;
        return Ok(c);
    }
    let cfg = load_config();
    let host = resolve_host(cli_host, &cfg);
    let sk = cfg.secret_key.ok_or_else(|| {
        anyhow::Error::new(CodedError {
            code: Code::AuthFailed,
            msg: "no keypair — run `fragment login` first".into(),
        })
    })?;
    let id = auth::Identity::from_secret_hex(&sk).ok_or_else(|| anyhow!("the config's secret_key is not a 64-hex secp256k1 secret ({})", config_path().display()))?;
    let mut c = api::Client::new(&host, id);
    c.verbose = verbose;
    Ok(c)
}

/// Did the operator ask for machine output? `--json` may sit anywhere on the
/// line (even after a token that failed to parse), so scan raw argv; the env
/// var is the documented equivalent.
fn json_env_flag() -> bool {
    std::env::var("FRAGMENT_OUTPUT").map(|v| v.eq_ignore_ascii_case("json")).unwrap_or(false)
        || std::env::args().any(|a| a == "--json")
}

// ---------- machine envelope (--json) ----------
// Success: ONE line {"ok":true,"data":…} on stdout, exit 0.
// Failure: {"ok":false,"error":{code,message,hint,id?}} on stdout, exit 1
// (2 for usage-class errors). Human mode prints `error: …` on stderr, and
// what to do next.

fn emit_ok(data: &impl Serialize) {
    println!(
        "{{\"ok\":true,\"data\":{}}}",
        serde_json::to_string(data).unwrap_or_else(|_| "null".into())
    );
}

fn ok_exit(data: &impl Serialize) -> ! {
    emit_ok(data);
    std::process::exit(0);
}

/// In `--json` mode: the success envelope, and exit 0.
fn json_exit(j: bool, data: &impl Serialize) {
    if j {
        ok_exit(data);
    }
}

/// Preserves a `fragment_core::schedule::check` refusal's platform error code
/// (`invalid_request`, `too_large`, `forbidden`, exit 1) instead of turning it
/// into `invalid_usage` (exit 2).
fn schedule_refusal(e: fragment_core::schedule::Refusal) -> anyhow::Error {
    anyhow::Error::new(CodedError { code: Code::of(e.code()), msg: e.to_string() })
}

/// A mistake in how the command was called: `invalid_usage`, exit 2.
fn usage(msg: impl Into<String>) -> anyhow::Error {
    anyhow::Error::new(CodedError { code: Code::InvalidUsage, msg: msg.into() })
}

/// The code of an error from anywhere in run(): a `CodedError` names its
/// own (the host's refusals and usage mistakes are coded where they
/// happen); a request that never got an answer is unavailable; anything
/// else is a failure here.
fn classify_err(e: &anyhow::Error) -> Code {
    if let Some(ce) = e.downcast_ref::<CodedError>() {
        return ce.code;
    }
    if e.chain().any(|c| c.downcast_ref::<reqwest::Error>().is_some()) {
        return Code::Unavailable;
    }
    Code::ServerError
}

/// The id of an operation call or a post that failed (the error's
/// context): a retry with it replays it, so the failure always names it.
#[derive(Debug)]
struct CallId {
    id: String,
    /// The command that sent it: `call` or `post`.
    command: &'static str,
}

impl CallId {
    fn call(id: &str) -> CallId {
        CallId { id: id.to_string(), command: "call" }
    }

    fn post(id: &str) -> CallId {
        CallId { id: id.to_string(), command: "post" }
    }
}

impl std::fmt::Display for CallId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let what = if self.command == "post" { "post" } else { "operation" };
        write!(f, "{what} id {}", self.id)
    }
}

/// The `--json` failure envelope's `error` for an error from anywhere in
/// run(), and its code. A failed operation call carries its id, and when
/// its outcome is unknown the hint says how to find it out.
fn error_body(e: &anyhow::Error) -> (Value, Code) {
    let code = classify_err(e);
    let call = e.downcast_ref::<CallId>();
    let hint = match call {
        Some(CallId { id, command }) if code == Code::OutcomeUnknown => {
            format!("the {command} may have run: `fragment {command}` it again with --id {id}, which replays it and never runs it twice")
        }
        _ => code.hint().to_string(),
    };
    let mut err = json!({ "code": code.as_str(), "message": format!("{e:#}"), "hint": hint });
    if let Some(CallId { id, .. }) = call {
        err["id"] = json!(id);
    }
    (err, code)
}

fn main() {
    let mut json_mode = json_env_flag();
    let result = match Cli::try_parse() {
        Ok(cli) => {
            // an MCP server's stdout is the protocol's alone: its failure to
            // start goes to stderr, whatever FRAGMENT_OUTPUT says
            json_mode &= !matches!(cli.cmd, Cmd::Mcp { .. });
            run(cli)
        }
        // help and version (exit 0), and clap's own usage text for a person (exit 2)
        Err(e) if !json_mode || !e.use_stderr() => e.exit(),
        Err(e) => Err(usage(e.to_string())),
    };
    let Err(e) = result else { return };
    let (err, code) = error_body(&e);
    if json_mode {
        println!("{{\"ok\":false,\"error\":{err}}}");
    } else {
        eprintln!("error: {e:#}");
        // what the host refused (or a call whose outcome is unknown), and
        // what to do about it
        if let (Some(_), Some(hint)) = (e.downcast_ref::<CodedError>(), err["hint"].as_str()) {
            eprintln!("hint: {hint}");
        }
    }
    std::process::exit(code.exit_status());
}

/// Opens `url` with the desktop's opener: started, never waited for. On
/// Linux, `xdg-open` runs a browser in the foreground when none is running,
/// and `fragment login` must see its approval without that browser closing.
fn open_link(opener: &str, url: &str) -> std::io::Result<std::process::Child> {
    std::process::Command::new(opener).arg(url).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn()
}

fn owner_label(owner: &fragment_proto::owner::OwnerRef) -> &str {
    use fragment_proto::owner::OwnerRef;
    match owner {
        OwnerRef::Org { name, .. } => name.as_deref().unwrap_or("Your org"),
        OwnerRef::Person { email, .. } => email.as_deref().unwrap_or("Someone"),
    }
}

/// Why an app can't move to its owner's org, when the server names none
/// (`yourOrg`): their org takes no app now (`GET /api/seat`'s `cantMove`,
/// in the server's words), or it is the org's already, or its owner is in
/// none with anyone else in it, which no retry changes
fn no_org_move(name: &str, o: &fragment_proto::owner::AppOwner, cant_move: Option<&str>) -> String {
    match (cant_move, &o.owner) {
        (_, fragment_proto::owner::OwnerRef::Org { .. }) => format!("{name} belongs to {} already.", owner_label(&o.owner)),
        (Some(why), _) => format!("You can’t move {name} to your org yet. {why}"),
        (None, fragment_proto::owner::OwnerRef::Person { .. }) => format!("You can’t move {name} to an org: only its owner can, into an org with someone else in it."),
    }
}

fn run(cli: Cli) -> Result<()> {
    let j = cli.json || json_env_flag();

    match cli.cmd {
        Cmd::Login { force, no_wait, no_browser } => {
            // an agent has no key to log in with: its computer signs for it
            if let Some(mode) = agent_mode()? {
                return Err(usage(format!("{} is an agent and needs no login: its computer signs each request as it (FRAGMENT_AS_AGENT)", mode.agent)));
            }
            // the key this machine signs with: the one it has, or a new one
            let key_existed = !force && load_config().secret_key.is_some();
            if !key_existed {
                save_config("secret_key", &auth::Identity::generate().secret_hex())?;
            }
            let c = require_client(&cli.host, cli.verbose)?;
            // whose is this key? (401 until someone signed in approves it)
            let me = || -> Result<Option<IdentityView>> {
                let r = c.get("/api/identities/me")?;
                match r.status {
                    401 => Ok(None),
                    _ => c.call_as(r).map(Some),
                }
            };
            let key = c.key()?;
            let mut done = me()?;
            // a host named with --host answered as a platform: it is this
            // machine's from now on, so neither `fragment login` again nor
            // any other command needs `--host` (`fragment host` changes it;
            // FRAGMENT_HOST is the environment's to keep naming, and saves
            // nothing)
            if cli.host.is_some() && load_config().host.as_deref() != Some(c.host.as_str()) {
                save_config("host", &c.host)?;
            }
            if done.is_none() {
                // a code for the person to type at the platform's `/cli`,
                // signed in (ten minutes good, once): no link approves a key,
                // only what they type from this terminal
                let begun: fragment_proto::CliCode = c.call_as(c.post_json("/cli/begin", &json!({}))?)?;
                // the page to type it at is this host's own: never one an
                // answer names, which the CLI would open in a browser
                let page = format!("{}/cli", c.host);
                // and the code is one a person can type, as the CLI shows it,
                // nothing else (a host's answer is printed to a terminal)
                let code = fragment_core::cli_code::normalize(&begun.code).map(|k| fragment_core::cli_code::display(&k)).ok_or_else(|| anyhow!("{} answered no code a person can type", c.host))?;
                let npub = key.npub();
                let tail = &npub[npub.len() - 8..];
                if no_wait {
                    json_exit(j, &json!({ "npub": npub, "pending": true, "code": code, "url": page, "expiresAt": begun.expires_at }));
                    println!("open {} in a browser where you are signed in, and type this code (good for ten minutes, once):\n  {}", page, code);
                    println!("the page should show a key ending in {tail}; then run `fragment login` again");
                    return Ok(());
                }
                eprintln!("open {}, sign in, and type this code (good for ten minutes, once):\n  {}\nthe page should show a key ending in {tail}", page, code);
                if !no_browser {
                    let _ = open_link(if cfg!(target_os = "macos") { "open" } else { "xdg-open" }, &page);
                }
                let t0 = std::time::Instant::now();
                while done.is_none() {
                    if t0.elapsed() > std::time::Duration::from_secs(600) {
                        anyhow::bail!("no one typed the code in ten minutes; run `fragment login` again for a fresh one");
                    }
                    std::thread::sleep(std::time::Duration::from_secs(2));
                    done = me()?;
                }
            }
            let v = done.expect("approved");
            // whom it acts as, by the email they sign in with: a key added
            // to someone else's account shows here at once (never echo the
            // key itself)
            json_exit(
                j,
                &json!({ "npub": key.npub(), "id": v.id, "email": v.email, "kind": v.kind, "owner": v.owner, "host": c.host, "config": config_path().display().to_string(), "existing": key_existed }),
            );
            println!("logged in as {} on {}", v.email.as_deref().unwrap_or(&v.id), c.host);
            println!("identity: {}", v.id);
            println!("key: {}", key.npub());
            return Ok(());
        }
        Cmd::Host { url } => {
            let cfg = load_config();
            match url {
                Some(url) => {
                    let url = url.trim_end_matches('/').to_string();
                    if !url.starts_with("https://") && !url.starts_with("http://") {
                        return Err(usage("host must be an http(s) URL, e.g. http://127.0.0.1:8790"));
                    }
                    let p = save_config("host", &url)?;
                    json_exit(j, &json!({ "host": url, "config": p.display().to_string() }));
                    println!("default host set: {url}");
                    println!("config: {}", p.display());
                }
                None => {
                    json_exit(j, &json!({ "host": resolve_host(&cli.host, &cfg) }));
                    println!("host: {}", resolve_host(&cli.host, &cfg));
                }
            }
            return Ok(());
        }
        Cmd::Guide => {
            print!("{}", agent_doc(GUIDE, &cli.host));
            return Ok(());
        }
        Cmd::Skill => {
            print!("{}", agent_doc(SKILL, &cli.host));
            return Ok(());
        }
        // a connected service's API, never the platform's: no host, no key
        Cmd::Connection { sub: ConnectionCmd::Accounts { provider } } => {
            let status = connected::run_accounts(&provider).map_err(|e| usage(format!("{e:#}")))?;
            std::process::exit(status);
        }
        Cmd::Connection { sub: ConnectionCmd::Call { provider, method, url, params, body, content_type, query, variables, headers, out, env, account, timeout } } => {
            let status = connected::run(connected::Call { provider, method, url, params, body, query, variables, content_type, headers, out, env, account, timeout }).map_err(|e| usage(format!("{e:#}")))?;
            std::process::exit(status);
        }
        Cmd::Operator { sub: OperatorCmd::Key { path } } => {
            let npub = operator::make_key(&path, write_secret_file)?;
            json_exit(j, &json!({ "npub": npub, "path": path.display().to_string() }));
            println!("{npub}");
            println!("its secret is in {} (0600): list the npub in the deployment's `operators`, and wipe with --key-file {}", path.display(), path.display());
            return Ok(());
        }
        Cmd::Operator { sub: OperatorCmd::Wipe { person, dry_run, yes, key_file } } => {
            let c = match operator::key_file(key_file.as_deref(), std::env::var(operator::KEY_FILE_ENV).ok()) {
                Some(file) => {
                    let mut c = api::Client::new(&resolve_host(&cli.host, &load_config()), operator::read_key(&file)?);
                    c.verbose = cli.verbose;
                    c
                }
                None => require_client(&cli.host, cli.verbose)?,
            };
            if dry_run || !yes {
                let r = operator::dry_run(&c, &person)?;
                json_exit(j, &r);
                operator::print(&r);
                if !dry_run {
                    println!("a wipe deletes all of it: say --dry-run to only see it, --yes to delete it");
                }
                return Ok(());
            }
            let (r, calls) = operator::wipe(&c, &person, |n, r| {
                if !j {
                    for ran in &r.ran {
                        let note = ran.note.as_deref().map(|n| format!(": {n}")).unwrap_or_default();
                        println!("  call {n}: {} {} ({} deleted){note}", ran.step, if ran.done { "done" } else { "not done" }, ran.deleted);
                    }
                }
            })?;
            json_exit(j, &json!({ "report": r, "calls": calls }));
            operator::print(&r);
            println!("wiped in {calls} call(s): nothing of theirs is left; their next sign-in is a new person");
            return Ok(());
        }
        Cmd::Operator { sub: OperatorCmd::Reach { key_file } } => {
            let c = operator_client(&cli.host, cli.verbose, key_file.as_deref())?;
            let (mut people, mut owned, mut unanswered) = (0u64, 0u64, 0u64);
            let (mut reaching, mut beyond) = (std::collections::BTreeMap::<String, u64>::new(), std::collections::BTreeMap::<String, u64>::new());
            let mut shared: Vec<String> = vec![];
            let mut after: Option<String> = None;
            loop {
                let page = admin_answer(&c, c.get(&format!("/api/admin/people?after={}", api::encode_q(after.as_deref().unwrap_or(""))))?)?;
                for p in page["people"].as_array().into_iter().flatten() {
                    let npub = p["npub"].as_str().context("a person without an npub")?;
                    let r = admin_answer(&c, c.get(&format!("/api/admin/people/{npub}/reach"))?)?;
                    people += 1;
                    owned += r["owned"].as_u64().unwrap_or(0);
                    unanswered += r["unanswered"].as_u64().unwrap_or(0);
                    for (into, field) in [(&mut reaching, "reaching"), (&mut beyond, "beyond")] {
                        for (kind, n) in r[field].as_object().into_iter().flatten() {
                            *into.entry(kind.clone()).or_default() += n.as_u64().unwrap_or(0);
                        }
                    }
                    // none from a release before it lists them
                    shared.extend(r["sharedAgents"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string));
                }
                match page["next"].as_str() {
                    Some(next) => after = Some(next.to_string()),
                    None => break,
                }
            }
            json_exit(j, &json!({ "people": people, "owned": owned, "reaching": reaching, "beyond": beyond, "sharedAgents": shared, "unanswered": unanswered }));
            let say = |m: &std::collections::BTreeMap<String, u64>| if m.is_empty() { "none".to_string() } else { m.iter().map(|(k, n)| format!("{n} {k}")).collect::<Vec<_>>().join(", ") };
            println!("{people} people, {owned} fragments owned ({unanswered} did not answer)");
            println!("with a key or a door: {}", say(&reaching));
            println!("of those, open by link or public: {}", say(&beyond));
            println!("agent fragments shared beyond their owner: {}", shared.len());
            for name in &shared {
                println!("  {name}");
            }
            return Ok(());
        }
        Cmd::Operator { sub: OperatorCmd::People { q, after, key_file } } => {
            let c = operator_client(&cli.host, cli.verbose, key_file.as_deref())?;
            let mut path = "/api/admin/people?".to_string();
            if let Some(q) = &q {
                path.push_str(&format!("q={}&", api::encode_q(q)));
            }
            if let Some(a) = &after {
                path.push_str(&format!("after={}", api::encode_q(a)));
            }
            let v = admin_answer(&c, c.get(&path)?)?;
            json_exit(j, &v);
            for p in v["people"].as_array().into_iter().flatten() {
                let seat = match &p["seat"] {
                    Value::Null => "no seat".to_string(),
                    s => format!(
                        "{} {}{}{}",
                        s["kind"].as_str().unwrap_or("?"),
                        if s["comped"] == true { "comped" } else { "paid" },
                        // why a good always-on seat's computer is not always on
                        if s["kind"] == "seat_always_on" && s["sleeps"] == true { ", lets it sleep" } else { "" },
                        if s["good"] == true { "" } else { " (lapsed)" }
                    ),
                };
                println!("{}  {}  {seat}  {}", p["npub"].as_str().unwrap_or("?"), p["email"].as_str().unwrap_or("-"), p["org"]["name"].as_str().unwrap_or(""));
            }
            if let Some(next) = v["next"].as_str() {
                println!("more: --after {next}");
            }
            return Ok(());
        }
        Cmd::Operator { sub: OperatorCmd::Person { npub, key_file } } => {
            let c = operator_client(&cli.host, cli.verbose, key_file.as_deref())?;
            let v = admin_answer(&c, c.get(&format!("/api/admin/people/{npub}"))?)?;
            json_exit(j, &v);
            println!("{}", serde_json::to_string_pretty(&v)?);
            return Ok(());
        }
        Cmd::Operator { sub: OperatorCmd::Pin { npub, image, key_file } } => {
            let c = operator_client(&cli.host, cli.verbose, key_file.as_deref())?;
            let v = admin_answer(&c, c.put_json(&format!("/api/admin/people/{npub}/computer/image"), &json!({ "image": image }))?)?;
            json_exit(j, &v);
            let runs = match v["version"].as_str() {
                Some(version) => format!("it runs {version}"),
                None => "it runs nothing now".to_string(),
            };
            let told = if v["notices"].as_array().is_some_and(|n| n.iter().any(|n| n["kind"] == "update")) { "; its owner is told an update is ready" } else { "" };
            println!("pinned {npub}'s computer to {}: {runs}, its next start runs {}{told}", v["image"].as_str().unwrap_or("?"), v["latest"].as_str().unwrap_or("?"));
            return Ok(());
        }
        Cmd::Operator { sub: OperatorCmd::SimplexMove { npub, agent, dry_run, yes, back, key_file } } => {
            let c = operator_client(&cli.host, cli.verbose, key_file.as_deref())?;
            let path = format!("/api/admin/people/{npub}/simplex-move");
            let ask = |act: &str| -> Result<Value> { admin_answer(&c, c.post_json(&path, &json!({ "agent": agent, "act": act }))?) };
            if back {
                let v = ask("back")?;
                json_exit(j, &v);
                match v["connector"].as_str() {
                    Some(c) => println!("{agent}'s SimpleX is on its computer again; {c} unbound and archived, its history kept"),
                    None => println!("{agent}'s SimpleX is on its computer again; no connector to archive"),
                }
                return Ok(());
            }
            if dry_run || !yes {
                let v = ask("plan")?;
                json_exit(j, &v);
                println!("{agent}: next, {}", simplex_next(v["record"]["step"].as_str().unwrap_or("")));
                println!("  its computer {}, its link {}", if v["awake"] == true { "awake" } else { "asleep" }, v["link"]["phase"].as_str().unwrap_or("unread"));
                if let Some(why) = v["blocked"].as_str() {
                    println!("  it may not begin: {why}");
                }
                if !dry_run {
                    println!("say --dry-run to only see it, --yes to move it");
                }
                return Ok(());
            }
            // bounded: a door links within minutes; each ask goes on from its record
            let t0 = std::time::Instant::now();
            loop {
                let v = ask("go").map_err(stopped_making)?;
                let step = v["record"]["step"].as_str().unwrap_or("?").to_string();
                if step == "done" || step == "offered" {
                    json_exit(j, &v);
                    let into = v["record"]["connector"].as_str().unwrap_or("?");
                    match step.as_str() {
                        "done" => println!("{agent}'s SimpleX moved into {into}: the same contact, its old chat archived"),
                        _ => println!("{agent}'s staged SimpleX chat moved into {into}: its person keeps it, or starts a new chat, on its setup page"),
                    }
                    return Ok(());
                }
                if !j {
                    println!("  {step}: {}", simplex_next(&step));
                }
                if t0.elapsed() > std::time::Duration::from_secs(15 * 60) {
                    json_exit(j, &v);
                    anyhow::bail!("{agent}'s move is at {step} after 15 minutes: --yes again goes on, --back goes back");
                }
                std::thread::sleep(std::time::Duration::from_secs(5));
            }
        }
        Cmd::Operator { sub: OperatorCmd::StartFrom { npub, save, key_file } } => {
            let c = operator_client(&cli.host, cli.verbose, key_file.as_deref())?;
            let v = admin_answer(&c, c.post_json(&format!("/api/admin/people/{npub}/computer/start-from"), &json!({ "save": save }))?)?;
            json_exit(j, &v);
            let aside: Vec<String> = v["saves"].as_array().into_iter().flatten().filter(|s| s["setAside"].is_i64()).filter_map(|s| s["number"].as_u64()).map(|n| n.to_string()).collect();
            let aside = match aside.is_empty() {
                true => "nothing set aside".to_string(),
                false => format!("set aside: {}", aside.join(", ")),
            };
            println!("{npub}'s computer starts from save {save} at its next wake ({aside}); it is {}", v["phase"].as_str().unwrap_or("?"));
            return Ok(());
        }
        Cmd::Operator { sub: OperatorCmd::Orgs { after, key_file } } => {
            let c = operator_client(&cli.host, cli.verbose, key_file.as_deref())?;
            let path = match &after {
                Some(a) => format!("/api/admin/orgs?after={}", api::encode_q(a)),
                None => "/api/admin/orgs".into(),
            };
            let v = admin_answer(&c, c.get(&path)?)?;
            json_exit(j, &v);
            for o in v["orgs"].as_array().into_iter().flatten() {
                println!(
                    "{}  {}  {} paid, {} comped, {} pending  {}",
                    o["id"].as_str().unwrap_or("?"),
                    o["name"].as_str().unwrap_or("?"),
                    o["paidSeats"],
                    o["compedSeats"],
                    o["pending"],
                    o["status"].as_str().unwrap_or("never paid")
                );
            }
            if let Some(next) = v["next"].as_str() {
                println!("more: --after {next}");
            }
            return Ok(());
        }
        Cmd::Operator { sub: OperatorCmd::Comp { email, kind, org, key_file } } => {
            let c = operator_client(&cli.host, cli.verbose, key_file.as_deref())?;
            let v = admin_answer(&c, c.post_json("/api/admin/seats", &json!({ "email": email, "kind": seat_kind(&kind)?, "org": org }))?)?;
            json_exit(j, &v);
            let held = if v["seat"]["person"].is_null() { "waiting on the email" } else { "held" };
            println!("{} {} for {} in {} ({held}{})", if v["created"] == true { "comped" } else { "already comped:" }, v["seat"]["seat"].as_str().unwrap_or("?"), email, v["org"]["name"].as_str().unwrap_or("?"), if v["mailed"] == true { ", mailed" } else { "" });
            println!("seat {}", v["seat"]["id"].as_str().unwrap_or("?"));
            return Ok(());
        }
        Cmd::Operator { sub: OperatorCmd::Uncomp { seat, key_file } } => {
            let c = operator_client(&cli.host, cli.verbose, key_file.as_deref())?;
            let v = admin_answer(&c, c.delete(&format!("/api/admin/seats/{seat}"))?)?;
            json_exit(j, &v);
            println!("ended the comp of {}", v["email"].as_str().unwrap_or("?"));
            return Ok(());
        }
        Cmd::Operator { sub: OperatorCmd::Trials { name, days, capacity, send, to, key_file } } => {
            let c = operator_client(&cli.host, cli.verbose, key_file.as_deref())?;
            if let Some(id) = send {
                let to = to.ok_or_else(|| usage("--send <id> mails to --to <email>"))?;
                let v = admin_answer(&c, c.post_json(&format!("/api/admin/trials/{id}/send"), &json!({ "email": to }))?)?;
                json_exit(j, &v);
                println!("mailed {}", v["to"].as_str().unwrap_or("?"));
                return Ok(());
            }
            if let Some(name) = name {
                // of the one seat sold, the always-on (the platform's default)
                let v = admin_answer(&c, c.post_json("/api/admin/trials", &json!({ "name": name, "days": days, "capacity": capacity }))?)?;
                json_exit(j, &v);
                println!("{}  {} ({} days of {}, {} places)  id {}", v["code"].as_str().unwrap_or("?"), v["name"].as_str().unwrap_or("?"), v["days"], v["kind"].as_str().unwrap_or("?"), v["capacity"], v["id"].as_str().unwrap_or("?"));
                return Ok(());
            }
            let v = admin_answer(&c, c.get("/api/admin/trials")?)?;
            json_exit(j, &v);
            for t in v["codes"].as_array().into_iter().flatten() {
                println!(
                    "{}  {}  {} days of {}  {}/{} used, {} open{}  id {}",
                    t["code"].as_str().unwrap_or("?"),
                    t["name"].as_str().unwrap_or("?"),
                    t["days"],
                    t["kind"].as_str().unwrap_or("?"),
                    t["subscribed"],
                    t["capacity"],
                    t["open"],
                    if t["active"] == true { "" } else { ", off" },
                    t["id"].as_str().unwrap_or("?")
                );
            }
            return Ok(());
        }
        Cmd::Operator { sub: OperatorCmd::Health { key_file } } => {
            let c = operator_client(&cli.host, cli.verbose, key_file.as_deref())?;
            let v = admin_answer(&c, c.get("/api/admin/health")?)?;
            json_exit(j, &v);
            println!("{}", serde_json::to_string_pretty(&v)?);
            return Ok(());
        }
        Cmd::Operator { sub: OperatorCmd::Wake { class, ids, key_file } } => {
            if class.is_empty() || !class.bytes().all(|b| b.is_ascii_alphabetic()) {
                return Err(usage("a class: Registry, Principal, Ledger, Fragment or Computer"));
            }
            let c = operator_client(&cli.host, cli.verbose, key_file.as_deref())?;
            let text = std::fs::read_to_string(&ids).with_context(|| format!("reading {}", ids.display()))?;
            let ids: Vec<&str> = text.split_whitespace().collect();
            let mut refused = Vec::new();
            for (n, id) in ids.iter().enumerate() {
                // a wake asked again runs nothing: retried as a read is
                let woke = c.post_json_by_id(&format!("/api/admin/objects/{class}/wake"), &json!({ "id": id })).and_then(|r| admin_answer(&c, r));
                if let Err(e) = woke {
                    eprintln!("{class} {id}: {e:#}");
                    refused.push(*id);
                }
                if !j && (n + 1) % 500 == 0 {
                    eprintln!("{} of {}", n + 1, ids.len());
                }
            }
            let ready = ids.len() - refused.len();
            if !refused.is_empty() {
                // stdout holds one line: with --json, main's failure envelope
                // alone (each refusal is on stderr, above)
                if !j {
                    println!("{ready} of {} {class} objects ready", ids.len());
                }
                let named = refused.iter().take(WAKE_NAMED_MAX).copied().collect::<Vec<_>>().join(", ");
                let more = refused.len().saturating_sub(WAKE_NAMED_MAX);
                let more = if more > 0 { format!(", and {more} more") } else { String::new() };
                return Err(anyhow!("{} of {} {class} objects did not wake (each, and why, on stderr): {named}{more}", refused.len(), ids.len()));
            }
            json_exit(j, &json!({ "class": class, "asked": ids.len(), "ready": ready }));
            println!("{ready} of {} {class} objects ready", ids.len());
            return Ok(());
        }
        Cmd::Operator { sub: OperatorCmd::Credit { org, usd, why, id, key_file } } => {
            let c = operator_client(&cli.host, cli.verbose, key_file.as_deref())?;
            let org = org_id(&org)?;
            // who credits: the person who holds the key, or a key no one holds, by itself
            let me = c.get("/api/identities/me")?;
            let by = match me.ok() {
                true => c.call_as::<IdentityView>(me)?.id,
                false => c.key()?.npub(),
            };
            let body = json!({ "id": id, "micros": micros_of(usd)?, "by": by, "why": why });
            admin_answer(&c, c.post_json(&format!("/api/ledger/org:{org}/grant"), &body)?)?;
            let line = org_ledger_line(&c, &org)?;
            json_exit(j, &json!({ "credited": body, "org": org }));
            println!("credited {org} {} ({id})", dollars(micros_of(usd)?));
            println!("{line}");
            return Ok(());
        }
        Cmd::Operator { sub: OperatorCmd::Budget { org, usd, id, key_file } } => {
            let c = operator_client(&cli.host, cli.verbose, key_file.as_deref())?;
            let org = org_id(&org)?;
            let id = id.unwrap_or_else(|| format!("cli-{:016x}", rand::random::<u64>()));
            let micros = if usd == 0.0 { 0 } else { micros_of(usd)? };
            admin_answer(&c, c.post_json(&format!("/api/ledger/org:{org}/budget"), &json!({ "id": id, "micros": micros }))?)?;
            let line = org_ledger_line(&c, &org)?;
            json_exit(j, &json!({ "org": org, "budgetMicros": micros }));
            println!("{line}");
            return Ok(());
        }
        Cmd::Operator { sub: OperatorCmd::Payer { org, person, id, key_file } } => {
            let c = operator_client(&cli.host, cli.verbose, key_file.as_deref())?;
            let org = org_id(&org)?;
            let id = id.unwrap_or_else(|| format!("cli-{:016x}", rand::random::<u64>()));
            let v = admin_answer(&c, c.post_json(&format!("/api/admin/orgs/{org}/payer"), &json!({ "id": id, "person": person }))?)?;
            json_exit(j, &v);
            println!("{org}'s credit is invoiced to {} ({})", v["email"].as_str().unwrap_or("?"), v["person"].as_str().unwrap_or("?"));
            return Ok(());
        }
        Cmd::Operator { sub: OperatorCmd::Moves { withdrawn, key_file } } => {
            let c = operator_client(&cli.host, cli.verbose, key_file.as_deref())?;
            let mut moves = vec![];
            let mut after = String::new();
            for _ in 0..MOVES_PAGES_MAX {
                let v = admin_answer(&c, c.get(&format!("/api/admin/migrations?after={}", api::encode_q(&after)))?)?;
                moves.extend(v["moves"].as_array().into_iter().flatten().filter(|m| !withdrawn || m["why"].is_string()).cloned());
                match v["next"].as_str() {
                    Some(next) => after = next.to_string(),
                    None => {
                        after.clear();
                        break;
                    }
                }
            }
            if !after.is_empty() {
                return Err(anyhow!("more than {MOVES_PAGES_MAX} pages of moves: read them with --json from the route, a page at a time"));
            }
            json_exit(j, &json!({ "moves": moves }));
            for m in &moves {
                println!("{}", move_line(m));
            }
            println!("{} {}", moves.len(), if withdrawn { "withdrawn by staff" } else { "moves" });
            return Ok(());
        }
        Cmd::Operator { sub: OperatorCmd::Withdraw { old, why, key_file } } => {
            let c = operator_client(&cli.host, cli.verbose, key_file.as_deref())?;
            let v = move_act(&c, &old, "withdraw", Some(why))?;
            json_exit(j, &v);
            println!("{}", move_line(&v));
            return Ok(());
        }
        Cmd::Operator { sub: OperatorCmd::Retry { old, key_file } } => {
            let c = operator_client(&cli.host, cli.verbose, key_file.as_deref())?;
            let v = move_act(&c, &old, "retry", None)?;
            json_exit(j, &v);
            println!("{}", move_line(&v));
            return Ok(());
        }
        Cmd::Operator { sub: OperatorCmd::RestartOld { old, key_file } } => {
            let c = operator_client(&cli.host, cli.verbose, key_file.as_deref())?;
            let v = move_act(&c, &old, "restart-old", None)?;
            json_exit(j, &v);
            println!("{}", move_line(&v));
            return Ok(());
        }
        Cmd::Operator { sub: OperatorCmd::Retire { old, key_file } } => {
            let c = operator_client(&cli.host, cli.verbose, key_file.as_deref())?;
            let v = move_act(&c, &old, "retire", None)?;
            json_exit(j, &v);
            println!("{}", move_line(&v));
            return Ok(());
        }
        Cmd::Operator { sub: OperatorCmd::Include { old, key_file } } => {
            let c = operator_client(&cli.host, cli.verbose, key_file.as_deref())?;
            let v = move_act(&c, &old, "include", None)?;
            json_exit(j, &v);
            match v["state"].as_str() {
                None => println!("{old}: withdrawn ahead of any roster, now forgotten"),
                Some("withdrawn") if v["why"].is_null() => println!("{}  (the roster dropped it: offered again once a roster lists it)", move_line(&v)),
                Some(_) => println!("{}", move_line(&v)),
            }
            return Ok(());
        }
        Cmd::Operator { sub: OperatorCmd::Notify { title, text, audience, level, banner, changelog, action_label, action_open, expires_days, key_file } } => {
            let c = operator_client(&cli.host, cli.verbose, key_file.as_deref())?;
            let (label, open) = match (changelog, action_label, action_open) {
                (Some(anchor), label, None) => {
                    let open = if anchor.is_empty() { "changelog".to_string() } else { format!("changelog#{}", anchor.trim_start_matches('#')) };
                    (Some(label.unwrap_or_else(|| "What's new".into())), Some(open))
                }
                (None, label, open) => (label, open),
                (Some(_), _, Some(_)) => return Err(usage("use either --changelog or --action-open, not both")),
            };
            let mut body = json!({
                "title": title,
                "audience": audience,
                "level": level,
                "quiet": !banner,
            });
            if let Some(t) = text {
                body["text"] = json!(t);
            }
            if let Some(l) = label {
                body["actionLabel"] = json!(l);
            }
            if let Some(o) = open {
                body["actionOpen"] = json!(o);
            }
            if let Some(days) = expires_days {
                if days == 0 {
                    return Err(usage("--expires-days must be at least 1"));
                }
                let now_ms = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_err(|_| anyhow::anyhow!("system clock before epoch"))?
                    .as_millis() as i64;
                body["expiresAt"] = json!(now_ms.saturating_add(i64::from(days) * 24 * 3_600 * 1_000));
            }
            let v = admin_answer(&c, c.post_json("/api/admin/notifications", &body)?)?;
            json_exit(j, &v);
            println!("{}  {} ({})", v["id"].as_str().unwrap_or("?"), v["title"].as_str().unwrap_or("?"), v["audience"].as_str().unwrap_or("?"));
            return Ok(());
        }
        Cmd::Operator { sub: OperatorCmd::Notifications { key_file } } => {
            let c = operator_client(&cli.host, cli.verbose, key_file.as_deref())?;
            let v = admin_answer(&c, c.get("/api/admin/notifications")?)?;
            json_exit(j, &v);
            for a in v["announcements"].as_array().into_iter().flatten() {
                println!(
                    "{}  {}  {}  {}{}",
                    a["id"].as_str().unwrap_or("?"),
                    a["audience"].as_str().unwrap_or("?"),
                    a["title"].as_str().unwrap_or("?"),
                    if a["quiet"] == true { "inbox" } else { "banner+inbox" },
                    if a["retractedAt"].is_null() { "" } else { "  [retracted]" }
                );
            }
            return Ok(());
        }
        Cmd::Operator { sub: OperatorCmd::Unnotify { id, key_file } } => {
            anyhow::ensure!(
                !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'),
                "invalid notification id {id:?}"
            );
            let c = operator_client(&cli.host, cli.verbose, key_file.as_deref())?;
            let v = admin_answer(&c, c.delete(&format!("/api/admin/notifications/{id}"))?)?;
            json_exit(j, &v);
            println!("retracted {}", v["id"].as_str().unwrap_or("?"));
            return Ok(());
        }
        Cmd::Operator { sub: OperatorCmd::Log { before, key_file } } => {
            let c = operator_client(&cli.host, cli.verbose, key_file.as_deref())?;
            let path = match before {
                Some(b) => format!("/api/admin/log?before={b}"),
                None => "/api/admin/log".into(),
            };
            let v = admin_answer(&c, c.get(&path)?)?;
            json_exit(j, &v);
            for e in v["entries"].as_array().into_iter().flatten() {
                println!("{}  {}  {}  {}  {}", e["n"], e["operator"].as_str().unwrap_or("?"), e["action"].as_str().unwrap_or("?"), e["target"].as_str().unwrap_or("?"), e["detail"].as_str().unwrap_or(""));
            }
            if let Some(next) = v["next"].as_u64() {
                println!("more: --before {next}");
            }
            return Ok(());
        }
        Cmd::New { dir, template, list } => {
            if list {
                for t in TEMPLATES {
                    println!("{} ({} files)", t.name, t.files.len());
                }
                return Ok(());
            }
            let dir = dir.ok_or_else(|| usage("usage: fragment new <dir> [--template <name>]"))?;
            let tpl_name = template.as_deref().unwrap_or("todo");
            let (created, skipped) = scaffold(&dir, tpl_name)?;
            for rel in &created {
                println!("  {rel}");
            }
            let created = created.len();
            println!("scaffolded '{tpl_name}' into {} ({created} files{})", dir.display(), if skipped > 0 { format!(", {skipped} existing left alone") } else { String::new() });
            println!("next:");
            println!("  fragment init <name> --template <tpl>  (scaffold + create + deploy in one step)");
            return Ok(());
        }
        // read here, changing nothing: no platform, no key
        Cmd::Checkouts { dir } => {
            let report = sync::changed_checkouts(&dir);
            if j {
                emit_ok(&report);
            } else {
                for path in &report.changed {
                    println!("local changes since the last sync in {path:?} — review before publishing");
                }
                for issue in &report.skipped {
                    eprintln!("skipped {issue}");
                }
                if report.changed.is_empty() && report.skipped.is_empty() {
                    println!("no changes since the last sync found under {}", dir.display());
                }
            }
            if !report.skipped.is_empty() {
                std::process::exit(1);
            }
            return Ok(());
        }
        Cmd::Home { sub } if !sub.calls() => {
            let done = home::run(sub, None)?;
            json_exit(j, &done);
            home::print(&done);
            return Ok(());
        }
        _ => {}
    }

    let c = require_client(&cli.host, cli.verbose)?;

    match cli.cmd {
        Cmd::Whoami | Cmd::Keys { sub: None | Some(KeysCmd::List) } => {
            let v: IdentityView = c.call_as(c.get("/api/identities/me")?)?;
            if let Some(mode) = c.agent() {
                // an agent: no key here, its computer's egress signs as it
                json_exit(j, &json!({ "agent": mode.agent, "for": mode.acting_for, "host": c.host, "identity": v }));
                print_identity(&v, "");
                println!("agent: {} (its computer signs each request as it)", mode.agent);
                if let Some(who) = &mode.acting_for {
                    println!("acting for: {who}");
                }
                println!("host: {}", c.host);
                return Ok(());
            }
            let npub = c.key()?.npub();
            json_exit(j, &json!({ "npub": npub, "host": c.host, "identity": v }));
            print_identity(&v, &npub);
            println!("host: {}", c.host);
        }
        Cmd::Keys { sub: Some(KeysCmd::Rotate) } => {
            let old = c;
            let old_key = old.key()?.clone();
            let fresh = auth::Identity::generate();
            // 1. the old key adds the new one, which proves itself inside
            let url = format!("{}/api/identities/me/keys", old.host);
            let proof = fresh.proof("POST", &url, old_key.pubkey_hex());
            old.call_as::<IdentityView>(old.post_json("/api/identities/me/keys", &json!({ "proof": proof }))?)?;
            // 2. this machine switches to it (both keys work until step 3)
            save_config("secret_key", &fresh.secret_hex())?;
            let new = require_client(&cli.host, cli.verbose)?;
            // 3. the new key revokes the old one
            let revoked = new.call_as::<IdentityView>(new.delete(&format!("/api/identities/me/keys/{}", old_key.pubkey_hex()))?);
            if let Err(e) = &revoked {
                eprintln!("the new key is in use, but revoking the old one failed: {e}\nrevoke it: fragment keys revoke {}", old_key.npub());
            }
            let v = revoked?;
            let new_npub = new.key()?.npub();
            json_exit(j, &json!({ "npub": new_npub, "revoked": old_key.npub(), "identity": v }));
            println!("{new_npub} replaces {} (revoked); every grant stays with {}", old_key.npub(), v.id);
        }
        Cmd::Keys { sub: Some(KeysCmd::Revoke { npub }) } => {
            let hex = fragment_core::npub::parse(&npub).ok_or_else(|| anyhow!("{npub} is not an npub or a 64-hex key"))?;
            if hex == c.key()?.pubkey_hex() {
                anyhow::bail!("that is the key this machine signs with: rotate it instead (`fragment keys rotate`)");
            }
            let v: IdentityView = c.call_as(c.delete(&format!("/api/identities/me/keys/{hex}"))?)?;
            json_exit(j, &v);
            println!("revoked {npub}");
        }
        Cmd::Create { name, visibility, show_tokens, template, title } => {
            let visibility = match visibility.as_deref() {
                Some(v) => Some(Visibility::parse(v).ok_or_else(|| usage(format!("--visibility is public, link, or members, not {v:?}")))?),
                None => None,
            };
            let title = title.or_else(|| template.as_deref().filter(|t| TEMPLATES.iter().any(|known| known.name == *t)).map(|_| apps::default_title(&name)));
            let body = fragment_proto::CreateFragment { visibility, template, title, ..to_create(&name) };
            let v: Created = c.call_as(c.post_json("/api/fragments", &body)?)?;
            if j {
                // its tokens are credentials: on request only (a transcript keeps what is printed)
                let mut data = serde_json::to_value(&v)?;
                if !show_tokens {
                    for token in ["viewToken", "inboxToken"] {
                        data.as_object_mut().expect("Created is an object").remove(token);
                    }
                }
                ok_exit(&data);
            }
            println!("created fragment {}", v.name);
            println!("  npub:         {}", v.npub);
            println!("  canonical:    {}", v.canonical);
            if show_tokens {
                let st: FragmentStatus = c.call_as(c.get(&format!("/api/f/{}/status", v.name))?)?;
                println!("  share link:   {}", share_link(&v.canonical, &v.view_token));
                println!("  webhook URL:  {}/api/f/{}/inbox?t={}", inbox_of(&c, &st), v.name, v.inbox_token);
            } else {
                println!("  its share link and webhook URL: fragment open {}", v.name);
            }
        }
        Cmd::List => {
            let v: FragmentList = c.call_as(c.get("/api/fragments")?)?;
            json_exit(j, &v);
            for f in &v.fragments {
                println!("{} ({})", f.name, f.role.as_str());
            }
        }
        Cmd::Access => {
            let v: fragment_proto::Access = c.call_as(c.get("/api/access")?)?;
            json_exit(j, &v);
            for f in &v.fragments {
                let open = f.sharing.map_or("?", |s| s.visibility.as_str());
                println!("{}\t{}\t{open}", f.name, f.kind.as_str());
                let Some(members) = &f.members else {
                    // asked of no fragment: no one else is in it, or past the view's bound
                    match f.sharing {
                        Some(s) if s.with_others() => println!("  {} people, {} invited: `fragment members list {}`", s.guests, s.invites.unwrap_or(0), f.name),
                        _ => println!("  only you and your agents"),
                    }
                    continue;
                };
                for m in members {
                    // an agent by its name (its fragment's title), else its label
                    let who = m.email.as_deref().or(fragment_core::face::title(m.title.as_deref())).or(m.name.as_deref()).unwrap_or(&m.principal);
                    let whose = match (&m.owner, &m.owner_email) {
                        (Some(_), Some(e)) => format!("\tagent of {e}"),
                        (Some(o), None) => format!("\tagent of {o}"),
                        _ => String::new(),
                    };
                    println!("  {}\t{who}{whose}", m.role.as_str());
                    // a person's agents reach what they do
                    for a in &m.agents {
                        println!("  {}\t  their agent {}", m.role.as_str(), fragment_core::face::title(a.title.as_deref()).or(a.name.as_deref()).unwrap_or(&a.principal));
                    }
                }
                if f.more > 0 {
                    println!("  and {} more: `fragment members list {}`", f.more, f.name);
                }
                for i in &f.invites {
                    println!("  invited {}\t{}", i.role.as_str(), i.email);
                }
            }
        }
        Cmd::Status { name } => {
            let v: FragmentStatus = c.call_as(c.get(&format!("/api/f/{name}/status"))?)?;
            json_exit(j, &v);
            println!("{}", serde_json::to_string_pretty(&v)?);
        }
        Cmd::Events { name, since, tail } => {
            // the host picks the newest for --tail: a page read from the
            // start and cut here showed the oldest events once the log
            // outgrew one page
            let query = match tail {
                Some(n) => format!("tail={n}"),
                None => format!("since={since}"),
            };
            let v = c.call(c.get(&format!("/api/f/{name}/events?{query}"))?)?;
            let evs = v["events"].as_array().cloned().unwrap_or_default();
            json_exit(j, &json!({ "events": evs }));
            for e in evs {
                let at = e["at"].as_u64().unwrap_or(0);
                let time = chrono_like(at / 1000);
                println!("[{}] {} {} — {}", e["id"], time, e["kind"].as_str().unwrap_or(""), e["summary"].as_str().unwrap_or(""));
            }
        }
        Cmd::Manifest { name } => {
            let v = c.call(c.get(&format!("/api/f/{name}/manifest"))?)?;
            json_exit(j, &v);
            println!("{}", serde_json::to_string_pretty(&v)?);
        }
        Cmd::Sync { name, dir, watch, mode, prune, live, apply_mass_delete } => {
            // never stream JSON envelopes mid-run: watch prints progress
            // lines forever; a json consumer would choke on line 2
            if j && watch {
                return Err(usage("sync --watch streams progress lines continuously, so --json does not apply: run single passes with --json (`fragment sync <name> --dir .`), or drop --json to watch"));
            }
            // every pass refuses it too (`read_local`); this one is before
            // the watcher takes the folder or anything is asked of the host
            sync::refuse_dir(&dir, dirs::home_dir().as_deref()).map_err(|e| usage(e.to_string()))?;
            let opts = SyncOptions {
                mode: match mode.as_deref() {
                    _ if live => Mode::Pull,
                    Some("push") => Mode::Push,
                    Some("pull") => Mode::Pull,
                    Some("mirror") | None => Mode::Mirror,
                    other => return Err(usage(format!("--mode must be push|pull|mirror, got {other:?}"))),
                },
                apply_mass_delete,
                prune: prune || live,
                live,
                writer_id: writer_id(&c),
            };
            if watch {
                watch::run(&c, &name, &dir, &opts)?;
                return Ok(());
            }
            let report = sync::sync_once(&c, &name, &dir, &opts).map_err(cs_anyhow)?;
            // scriptable exit codes survive the envelope (3 conflicts, 4 guard)
            if j {
                emit_ok(&report);
            } else {
                println!("sync {} ({})", name, dir.display());
                report.print();
                if let Some(note) = report.local_copy_note(&name, &dir) {
                    println!("{note}");
                }
            }
            std::process::exit(report.exit_code());
        }
        Cmd::Rm { name, yes } => {
            let name = c.fragment(&name)?;
            if !yes && std::io::stdin().is_terminal() {
                eprintln!("Delete {name} for everyone in it? Its pages, data and files go. This can't be undone.");
                eprint!("Type {name} to delete it: ");
                let mut typed = String::new();
                std::io::stdin().read_line(&mut typed)?;
                if !rm_confirmed(&name, &typed) {
                    return Err(usage(format!("nothing deleted: that was not {name}")));
                }
            }
            c.call(c.delete(&format!("/api/f/{name}"))?)?;
            json_exit(j, &json!({ "deleted": true, "name": name }));
            println!("deleted {name} for everyone in it: its pages, data and files go, and the name is free.");
        }
        Cmd::Archive { name } => {
            let done = set_archived(&c, &name, true)?;
            json_exit(j, &done);
            println!("archived {}: out of your lists, for you alone. `fragment unarchive {}` brings it back.", done.name, done.name);
        }
        Cmd::Unarchive { name } => {
            let done = set_archived(&c, &name, false)?;
            json_exit(j, &done);
            println!("unarchived {}: back in your lists.", done.name);
        }
        Cmd::Verify { name, dir, page: Some(path), from } => {
            let path = fragment_proto::RepoPath::parse(&path).map_err(|e| usage(e.to_string()))?;
            let file = from.unwrap_or_else(|| dir.join(path.as_str()));
            let state = sync::verify_page(&c, &name, path.as_str(), &file)?;
            if j {
                emit_ok(&json!({ "path": path.as_str(), "state": state }));
            } else {
                println!("{}: {}", path.as_str(), state.message());
            }
            std::process::exit(state.exit_code());
        }
        Cmd::Verify { name, dir, .. } => {
            let report = sync::verify(&c, &name, &dir).map_err(cs_anyhow)?;
            if j {
                emit_ok(&report);
            } else {
                println!("verify {} ({})", name, dir.display());
                report.print();
            }
            std::process::exit(report.exit_code());
        }
        Cmd::Awake { reason, time, end } => {
            let held = awake::run(&c, reason, time, end)?;
            json_exit(j, &held);
            println!("{}", awake::said(&held, jiff::Timestamp::now().as_millisecond()));
        }
        Cmd::Read { name, path } => {
            let r = c.get(&format!("/api/f/{name}/file?path={}", api::encode_q(&path)))?;
            if !r.ok() {
                return Err(anyhow::Error::new(r.refusal()));
            }
            // --json carries text as it is, and other bytes as base64
            match String::from_utf8(r.body) {
                Ok(text) => {
                    json_exit(j, &json!({ "path": path, "text": text }));
                    print!("{text}");
                }
                Err(e) => {
                    let bytes = e.into_bytes();
                    json_exit(j, &json!({ "path": path, "base64": base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &bytes) }));
                    std::io::Write::write_all(&mut std::io::stdout(), &bytes)?;
                }
            }
        }
        Cmd::Write { name, paths, from, text, dir, message } => {
            // the files API's own caps (docs/api.md), refused before they are sent
            let (max, most) = (fragment_proto::limits::API_FILES_WRITE_MAX_BYTES, fragment_proto::limits::FILE_WRITES_MAX);
            let files: Vec<(String, String)> = match &dir {
                Some(dir) => {
                    if paths.len() > most {
                        return Err(usage(format!("one write is at most {most} files; split it into writes that each stand alone")));
                    }
                    let mut files = Vec::with_capacity(paths.len());
                    for path in &paths {
                        // a repo path, so its file is under the folder
                        let at = fragment_proto::RepoPath::parse(path).map_err(|not| usage(not.to_string()))?;
                        let file = dir.join(at.as_str());
                        let text = std::fs::read_to_string(&file).with_context(|| format!("reading {} (a file written this way is text; sync a folder for others)", file.display()))?;
                        files.push((path.clone(), text));
                    }
                    files
                }
                None => {
                    let [path] = paths.as_slice() else {
                        return Err(usage("--text and --from write one file: name one path, or several with --dir"));
                    };
                    let text = match (from, text) {
                        (Some(f), None) if f.as_os_str() == "-" => {
                            let mut t = String::new();
                            std::io::Read::read_to_string(&mut std::io::stdin(), &mut t).context("reading stdin (a file is text)")?;
                            t
                        }
                        (Some(f), None) => std::fs::read_to_string(&f).with_context(|| format!("reading {} (a file written this way is text; sync a folder for others)", f.display()))?,
                        (None, Some(t)) => t,
                        _ => return Err(usage("name the file's text: --text TEXT, or --from FILE (- for stdin), or several files with --dir")),
                    };
                    if text.len() > max {
                        return Err(usage(format!("a file written this way is at most {} KiB; sync a folder for larger ones", max / 1024)));
                    }
                    vec![(path.clone(), text)]
                }
            };
            let total: usize = files.iter().map(|(_, text)| text.len()).sum();
            if total > max {
                return Err(usage(format!("one write is at most {} KiB in all; split it into writes that each stand alone", max / 1024)));
            }
            let msg = message.unwrap_or_else(|| match files.as_slice() {
                [(path, _)] => format!("write {path}"),
                _ => format!("write {} files", files.len()),
            });
            let body: Vec<Value> = files.iter().map(|(path, text)| json!({ "path": path, "text": text })).collect();
            let r = c.post_json(&format!("/api/f/{name}/files"), &json!({ "files": body, "message": msg }))?;
            let v: Value = c.call_as(r)?;
            let short = v["commit"].as_str().map(|c| &c[..8.min(c.len())]).unwrap_or("?").to_string();
            if dir.is_some() {
                json_exit(j, &json!({ "paths": paths, "commit": v["commit"] }));
                println!("wrote {} files to main in one commit ({short}); `fragment deploy {name}` puts it live", files.len());
            } else {
                json_exit(j, &json!({ "path": paths[0], "commit": v["commit"] }));
                println!("wrote {} to main ({short}); `fragment deploy {name}` puts it live", paths[0]);
            }
        }
        Cmd::Deploy { name, dir, note } => {
            let deployed = deploy(&c, &name, dir.as_deref(), note.as_deref())?;
            let synced = match &deployed {
                Deployed::Guarded(report) => Some(report),
                Deployed::Live { synced, .. } => synced.as_ref(),
            };
            if let (Some(report), false) = (synced, j) {
                report.print();
            }
            let Deployed::Live { live_tip, changed, .. } = deployed else {
                let dir = dir.as_deref().unwrap_or(Path::new("."));
                anyhow::bail!("sync refused a mass deletion — deploy aborted before moving live. If the deletions are intended, run `fragment sync {} --dir {} --apply-mass-delete` first, then deploy again.", name, dir.display());
            };
            let st = refused_live(&c, &name, &live_tip, changed)?;
            let live_url = &st.urls.canonical;
            let mut data = json!({ "live": live_url, "liveTip": live_tip });
            if let Some(changed) = changed {
                data["changed"] = json!(changed);
            }
            json_exit(j, &data);
            if changed == Some(false) {
                println!("{}", nothing_changed(&live_tip));
            }
            println!("live: {live_url}");
            if let (Visibility::Link, Some(tok)) = (st.visibility, &st.view_token) {
                println!("share link: {}", share_link(live_url, tok));
            }
        }
        Cmd::Rollback { name, to } => {
            let storage = CodeStorage::connect(&c, &name, Wants::Write).map_err(cs_anyhow)?;
            let history = storage.list_commits(LIVE, 30).map_err(cs_anyhow)?;
            let live_tip = history.first().map(|cm| cm.sha.clone())
                .ok_or_else(|| anyhow!("live has no deploys yet (see `fragment deploy {name}`)"))?;
            let target = match to {
                Some(s) => s,
                None => history.get(1).map(|cm| cm.sha.clone())
                    .ok_or_else(|| anyhow!("no earlier deploy to roll back to (see `fragment drafts {name}`)"))?,
            };
            let author = Author::writer(&writer_id(&c));
            let new_tip = storage.restore_live(&target, &live_tip, &format!("rollback {name} to {target}"), &author)
                .map_err(cs_anyhow)?;
            sync::refresh_pins(&c, &name, LIVE);
            json_exit(j, &json!({ "rolledBackTo": target, "liveTip": new_tip }));
            println!("rolled back to {}: live is now {}", &target[..8.min(target.len())], &new_tip[..8.min(new_tip.len())]);
        }
        Cmd::Drafts { name } => {
            let storage = CodeStorage::connect(&c, &name, Wants::Read).map_err(cs_anyhow)?;
            let commits = storage.list_commits(LIVE, 30).map_err(cs_anyhow)?;
            json_exit(j, &json!({ "deploys": commits }));
            if commits.is_empty() {
                println!("(no deploys yet)");
                return Ok(());
            }
            for (i, cm) in commits.iter().enumerate() {
                println!(
                    "{} {}{}  {}",
                    &cm.sha[..8.min(cm.sha.len())],
                    if i == 0 { "[live] " } else { "" },
                    cm.message,
                    cm.date,
                );
            }
            println!("roll back with: fragment rollback {name} --to <sha>");
        }

        Cmd::Rename { name, title } => {
            let result = apps::rename(&c, &name, &title)?;
            json_exit(j, &result);
            println!("{}: {}", result["name"].as_str().unwrap_or(&name), result["title"].as_str().unwrap_or(&title));
        }
        Cmd::Home { sub } => {
            let done = home::run(sub, Some(&c))?;
            json_exit(j, &done);
            home::print(&done);
        }
        Cmd::Session { sub } => {
            let imported = session::run(&c, sub)?;
            json_exit(j, &imported);
            session::print(&imported);
        }
        Cmd::Icon { sub } => {
            let result = apps::icon(&c, sub, !j)?;
            json_exit(j, &result);
            println!("{}", serde_json::to_string_pretty(&result)?);
        }
        Cmd::Preview { name } => {
            let result = apps::preview(&c, &name)?;
            json_exit(j, &result);
            println!("Preview requested. Check it with `fragment status {name}`.");
        }
        Cmd::Address { name, label } => {
            let result = apps::address(&c, &name, label.as_deref())?;
            json_exit(j, &result);
            match result["address"]["url"].as_str() {
                Some(url) => println!("{url}"),
                None => println!("No public address. Claim one with `fragment address {name} <label>` (first come, stays with this app)."),
            }
        }
        Cmd::Init { name, template, title } => {
            let title = apps::checked_title(title.as_deref().unwrap_or(&apps::default_title(&name)))?;
            let dir = std::env::current_dir()?.join(&name);
            if dir.exists() {
                anyhow::bail!("{} already exists", dir.display());
            }
            let tpl_name = template.as_deref().unwrap_or("todo");
            scaffold(&dir, tpl_name)?;
            // stamp the fragment's name into the manifest BEFORE the first
            // sync — fragment.json is a git file and rides the commit
            let mf = dir.join("fragment.json");
            if mf.exists() {
                let mut m: Value = serde_json::from_str(&std::fs::read_to_string(&mf)?)?;
                if let Value::Object(o) = &mut m {
                    o.insert("name".into(), Value::String(name.clone()));
                    apps::set_title(&mut m, &title)?;
                }
                std::fs::write(&mf, serde_json::to_vec_pretty(&m)?)?;
            }
            if !j {
                println!("scaffolded '{tpl_name}' into {}", dir.display());
            }
            let created = c.post_json("/api/fragments", &to_create(&name)).and_then(|r| c.call_as::<Created>(r));
            let name = match created {
                Ok(made) => made.name,
                Err(e) => {
                    // nothing was created, so leave nothing here either: the same init can be retried
                    let _ = std::fs::remove_dir_all(&dir);
                    return Err(e);
                }
            };
            // the name the platform made it under, in full (`todo--k3x9`)
            if mf.exists() {
                let mut m: Value = serde_json::from_str(&std::fs::read_to_string(&mf)?)?;
                if let Value::Object(o) = &mut m {
                    o.insert("name".into(), Value::String(name.clone()));
                }
                std::fs::write(&mf, serde_json::to_vec_pretty(&m)?)?;
            }
            // push the scaffold, then point live at it — the first deploy
            // is the real site, not an empty one
            let Deployed::Live { synced: Some(report), .. } = deploy(&c, &name, Some(&dir), None)? else {
                anyhow::bail!("the first deploy of {name} did not go live");
            };
            if !j {
                report.print();
            }
            let st: FragmentStatus = c.call_as(c.get(&format!("/api/f/{name}/status"))?)?;
            let canon = st.urls.canonical.clone();
            let shared = match (st.visibility, &st.view_token) {
                (Visibility::Link, Some(tok)) => Some(share_link(&canon, tok)),
                _ => None,
            };
            let webhook = st.inbox_token.as_ref().map(|tok| format!("{}/api/f/{}/inbox?t={tok}", inbox_of(&c, &st), st.name));
            if j {
                let mut data = json!({
                    "canonical": canon,
                    "webhookUrl": webhook,
                    "folder": dir.display().to_string(),
                    "status": st,
                });
                if let Some(link) = &shared {
                    data["shareLink"] = json!(link);
                }
                ok_exit(&data);
            }
            println!("live: {}", canon);
            if let Some(link) = &shared {
                println!("share link: {link}");
            }
            if let Some(url) = &webhook {
                println!("webhook URL: {url}");
            }
            println!("folder: {}", dir.display());
        }
        Cmd::Runs { name, run: Some(id), .. } => {
            let v: Run = c.call_as(c.get(&format!("/api/f/{name}/runs/{id}"))?)?;
            json_exit(j, &v);
            println!("{}", serde_json::to_string_pretty(&v)?);
            if v.withheld {
                eprintln!("its input and error are withheld: they may hold a record of channel {}, which your role may not read", v.trigger.as_deref().unwrap_or("?"));
            }
        }
        Cmd::Export { out } => {
            use fragment_proto::export::{ExportState, ExportView};
            let mut v: ExportView = c.call_as(c.post_json("/api/export", &json!({}))?)?;
            // bounded: a build fails past its own time (`BUILD_MAX_MS`), and so does this wait
            let t0 = std::time::Instant::now();
            let most = std::time::Duration::from_millis(fragment_core::export::limits::BUILD_MAX_MS as u64 + 600_000);
            while v.state == ExportState::Building {
                if t0.elapsed() > most {
                    return Err(anyhow!("export {} is still building after {} hours", v.id, most.as_secs() / 3600));
                }
                if !j {
                    eprint!("\rbuilding export {}: {} of {} parts, {} bytes   ", v.id, v.progress.done, v.progress.total, v.progress.bytes);
                }
                std::thread::sleep(std::time::Duration::from_secs(2));
                let status: fragment_proto::export::ExportStatus = c.call_as(c.get("/api/export")?)?;
                v = status.export.ok_or_else(|| anyhow!("the export went away as it was built"))?;
            }
            if !j {
                eprintln!();
            }
            let (Some(download), ExportState::Ready) = (v.download.clone(), v.state) else {
                let why = v.error.as_ref().map_or_else(|| format!("{:?}", v.state), |e| format!("{:?}: {}", e.code, e.message));
                return Err(anyhow!("export {} did not finish: {why}", v.id));
            };
            let day = fragment_core::export::rfc3339(v.started_at)[..10].to_string();
            let out = out.unwrap_or_else(|| PathBuf::from(format!("fragment-export-{day}.tar")));
            let n = c.download(&download, &out, v.size.unwrap_or(0))?;
            if Some(n) != v.size {
                return Err(anyhow!("{} holds {n} bytes, not the export's {}: download it again", out.display(), v.size.unwrap_or(0)));
            }
            json_exit(j, &json!({ "export": v, "out": out }));
            println!("{}: export {} ({n} bytes), kept until it expires", out.display(), v.id);
        }
        Cmd::Ledger { sub } => match sub {
            None => {
                let v: LedgerStatus = c.call_as(c.get("/api/ledger")?)?;
                json_exit(j, &v);
                let plan = serde_json::to_value(v.plan)?.as_str().unwrap_or("").to_string();
                let credit = if v.balance_micros < 0 { format!("{} owed", dollars(-v.balance_micros)) } else { format!("{} left", dollars(v.balance_micros)) };
                println!("{}: {credit}, plan {plan}", v.month);
                println!("{}", standing_text(&v.standing));
                for f in &v.fragments {
                    println!("  {}\t{} of its {} cap", f.fragment, dollars(f.spent_micros), dollars(f.cap_micros));
                }
            }
            Some(LedgerCmd::Grant { who, usd, why, id }) => {
                if who.starts_with("org:") {
                    return Err(usage("an org is credited by `fragment operator credit <org> <usd> --why W --id REF`, its invoice's or payment's reference"));
                }
                let me: IdentityView = c.call_as(c.get("/api/identities/me")?)?;
                let id = id.unwrap_or_else(|| format!("cli-{:016x}", rand::random::<u64>()));
                let body = json!({ "id": id, "micros": micros_of(usd)?, "by": me.id, "why": why });
                c.call(c.post_json(&format!("/api/ledger/{who}/grant"), &body)?)?;
                json_exit(j, &json!({ "granted": body }));
                println!("granted {who} {} ({id})", dollars(micros_of(usd)?));
            }
        },
        Cmd::Cap { name, usd } => {
            let micros = match usd.as_str() {
                "default" => None,
                n => Some(micros_of(n.parse::<f64>().map_err(|_| usage("a cap is dollars, or `default`"))?)?),
            };
            let id = format!("cli-{:016x}", rand::random::<u64>());
            let v = c.call(c.put_json(&format!("/api/f/{name}/cap"), &json!({ "id": id, "micros": micros }))?)?;
            json_exit(j, &v);
            println!("{name}: {} a month{}", dollars(v["capMicros"].as_i64().unwrap_or(0)), if v["default"] == true { " (the default)" } else { "" });
        }

        Cmd::Triggers { name } => {
            let v = c.call(c.get(&format!("/api/f/{name}/triggers"))?)?;
            json_exit(j, &v);
            let rows = v["triggers"].as_array().cloned().unwrap_or_default();
            for t in &rows {
                let on = ["cron", "channel", "files"]
                    .iter()
                    .find_map(|k| t[*k].as_str().map(|v| format!("{k} {v}")))
                    .or_else(|| ["installed", "woke"].into_iter().find(|k| t[*k] == true).map(str::to_string))
                    .unwrap_or_default();
                let next = t["nextAt"].as_u64().map(|n| format!("\tnext {} UTC", chrono_like(n / 1000))).unwrap_or_default();
                let paused = if t["paused"].as_bool().unwrap_or(false) { "\tPAUSED" } else { "" };
                println!("{on}\t→ {}{next}{paused}", t["run"].as_str().unwrap_or("?"));
            }
            if rows.is_empty() {
                println!("(no triggers)");
            }
        }
        Cmd::Runs { name, run: None, status, limit } => {
            let mut path = format!("/api/f/{name}/runs?limit={limit}");
            if let Some(s) = &status {
                path.push_str(&format!("&status={}", encode_q(s)));
            }
            let v: RunList = c.call_as(c.get(&path)?)?;
            json_exit(j, &v);
            for r in &v.runs {
                let cost = r.cost_micros.map(dollars).unwrap_or_default();
                println!("#{}\t{}\t{}\t{}\tattempt {}\t{cost}", r.id, r.via.as_str(), r.op, r.status.as_str(), r.attempt);
                if let Some(e) = &r.error {
                    println!("  {}", e.chars().take(120).collect::<String>());
                } else if r.withheld {
                    println!("  (its error, if any, is withheld: your role may not read channel {})", r.trigger.as_deref().unwrap_or("?"));
                }
            }
            if v.runs.is_empty() {
                println!("(no runs)");
            }
            let held = v.counts.get(fragment_proto::RunStatus::Held.as_str()).copied().unwrap_or(0);
            if held > 0 {
                println!("\n{held} held run(s) — `fragment replay {name} <run-id>` after fixing");
            }
        }
        Cmd::Pause { name, op } => {
            let v = c.call(c.post_json(&format!("/api/f/{name}/pause"), &json!({ "op": op, "paused": true }))?)?;
            json_exit(j, &v);
            println!("paused the triggers of '{op}' (calls still work; unpause with `fragment unpause`)");
        }
        Cmd::Unpause { name, op } => {
            let v = c.call(c.post_json(&format!("/api/f/{name}/pause"), &json!({ "op": op, "paused": false }))?)?;
            json_exit(j, &v);
            println!("unpaused '{op}'");
        }
        Cmd::Replay { name, run } => {
            let v = c.call(c.post_json(&format!("/api/f/{name}/replay"), &json!({ "run": run }))?)?;
            json_exit(j, &v);
            println!("run #{run} queued again (attempt {}); follow it with `fragment runs {name} {run}`", v["attempt"]);
        }
        Cmd::Rotate { name, inbox, view } => {
            // flags narrow the default both-scopes rotation
            let scopes = match (inbox, view) {
                (true, false) => vec!["inbox"],
                (false, true) => vec!["view"],
                _ => vec!["inbox", "view"],
            };
            let body = json!({ "scopes": scopes });
            let v: Rotated = c.call_as(c.post_json(&format!("/api/f/{name}/rotate"), &body)?)?;
            json_exit(j, &v);
            let st: FragmentStatus = c.call_as(c.get(&format!("/api/f/{name}/status"))?)?;
            println!("rotated: {}", v.rotated.join(", "));
            println!("New webhook URL: {}/api/f/{}/inbox?t={}", inbox_of(&c, &st), st.name, v.inbox_token);
            println!("New share link: {}", share_link(&st.urls.canonical, &v.view_token));
        }
        Cmd::Secret { sub } => match sub {
            SecretCmd::Set { name, key, hosts } => {
                let value = from_env_or_stdin(&key, &format!("value for {key}"))?;
                let set = c.call(c.put_json(&format!("/api/f/{name}/secrets/{key}"), &PutSecret { value, hosts })?)?;
                // names and hosts only — values never travel back
                json_exit(j, &json!({ "name": name, "key": key, "set": true, "hosts": set["hosts"] }));
                println!("secret {key} set on {name}, for {}", set["hosts"].as_array().into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>().join(", "));
            }
            SecretCmd::List { name } => {
                let v: SecretList = c.call_as(c.get(&format!("/api/f/{name}/secrets"))?)?;
                json_exit(j, &v);
                for s in &v.secrets {
                    match s.hosts.is_empty() {
                        true => println!("{}  (no host: it fills nowhere until set again with --to)", s.name),
                        false => println!("{}  {}", s.name, s.hosts.join(" ")),
                    }
                }
            }
            SecretCmd::Rm { name, key } => {
                c.call(c.delete(&format!("/api/f/{name}/secrets/{key}"))?)?;
                json_exit(j, &json!({ "name": name, "key": key, "removed": true }));
                println!("secret {key} removed");
            }
        },
        Cmd::Grant { sub } => match sub {
            GrantCmd::Add { name, target, op } => {
                let g: CallGrant = c.call_as(c.put_json(&format!("/api/f/{name}/grants"), &PutCallGrant { target, op })?)?;
                let auto_gardener = if g.op == "ingest" { gardener::auto_enable_if_brain(&c, &g.target) } else { None };
                json_exit(j, &g);
                println!("granted {name} -> {}/{}", g.target, g.op);
                if let Some(auto) = auto_gardener {
                    println!(
                        "enabled default {} Gardener on {} for {} (quiet; runs only when captures are pending)",
                        auto["cadence"].as_str().unwrap_or("daily"),
                        auto["agent"].as_str().unwrap_or("?"),
                        g.target,
                    );
                }
            }
            GrantCmd::List { name } => {
                let v: CallGrantList = c.call_as(c.get(&format!("/api/f/{name}/grants"))?)?;
                json_exit(j, &v);
                for g in &v.grants {
                    println!("{}  {}", g.target, g.op);
                }
            }
            GrantCmd::Rm { name, target, op } => {
                let v: CallGrantRemoved = c.call_as(c.delete(&format!("/api/f/{name}/grants/{target}/{op}"))?)?;
                json_exit(j, &v);
                println!("revoked {name} -> {}/{}", v.target, v.op);
            }
        },
        Cmd::Gardener { sub } => match sub {
            GardenerCmd::Status { brain } => {
                let st = gardener::status(&c, &brain)?;
                json_exit(j, &st);
                let cadence = st["cadence"].as_str().unwrap_or("off");
                let agent = st["agent"].as_str().unwrap_or("(none)");
                let digest = st["digestChat"].as_str().unwrap_or("quiet (wiki only)");
                let pending = st["pending"].as_u64().unwrap_or(0);
                let last = st["lastGardenedAt"].as_i64().map(|ms| chrono_like(ms.max(0) as u64 / 1000)).unwrap_or_else(|| "never".into());
                println!("{}  cadence: {cadence}  agent: {agent}  digest: {digest}", st["brain"].as_str().unwrap_or(&brain));
                println!("last gardened: {last}  pending: {pending}");
                if let Some(summary) = st["lastSummary"].as_str().filter(|s| !s.is_empty()) {
                    println!("last summary: {summary}");
                }
                if st["needsGardener"] == true {
                    println!("WARNING: {}", st["reason"].as_str().unwrap_or("designated Gardener lost access; reassign with `fragment gardener set`"));
                }
            }
            GardenerCmd::Set { brain, cadence, agent, digest_chat, quiet } => {
                let st = gardener::set(&c, &brain, cadence.as_deref(), agent.as_deref(), digest_chat.as_deref(), quiet)?;
                json_exit(j, &st);
                let cadence = st["cadence"].as_str().unwrap_or("off");
                let agent = st["agent"].as_str().unwrap_or("(none)");
                let digest = st["digestChat"].as_str().unwrap_or("quiet (wiki only)");
                println!("{}  gardener updated: cadence={cadence}, agent={agent}, digest={digest}", st["brain"].as_str().unwrap_or(&brain));
                if let Some(sid) = st["scheduleId"].as_i64() {
                    println!("schedule #{sid} installed on {agent}");
                }
            }
            GardenerCmd::Run { brain, force } => {
                let res = gardener::run(&c, &brain, force)?;
                json_exit(j, &res);
                if res["fired"] == true {
                    println!("triggered Gardener {} for {}", res["agent"].as_str().unwrap_or("?"), res["brain"].as_str().unwrap_or(&brain));
                } else {
                    println!("skipped: {} (pass --force to run anyway)", res["reason"].as_str().unwrap_or("no pending captures"));
                }
            }
        },
        Cmd::Vault { sub } => match sub {
            VaultCmd::Set { name, agents, apps, connection, account, hosts, header, format, query, basic, sign, keep_value } => {
                use fragment_proto::vault::{ConnectionRef, Place, PutSecret as PutVault, Secret};
                let (value, place, conn) = match connection {
                    Some(provider) => (None, Place::default(), Some(ConnectionRef { provider, account })),
                    None => {
                        let place = Place { header, format, query, basic, sign };
                        let value = if keep_value { None } else { Some(vault_value(&name)?) };
                        (value, place, None)
                    }
                };
                let is_conn = conn.is_some();
                let set: Secret = c.call_as(c.put_json(&format!("/api/vault/{name}"), &PutVault { value, hosts, place, agents, apps, people: vec![], connection: conn, held: None, renew: vec![] })?)?;
                // what was set, never the value
                json_exit(j, &set);
                let users = set.agents.iter().cloned().chain(set.apps.iter().map(|a| format!("{} as {}", a.app, a.key))).collect::<Vec<_>>().join(", ");
                if let Some(ref conn) = set.connection {
                    let which = match &conn.account {
                        Some(id) => format!("{} ({id})", conn.provider),
                        None => conn.provider.clone(),
                    };
                    println!("connection {name} ({which}) lent to {users}");
                } else {
                    let kept = if keep_value { ", its value kept" } else { "" };
                    match set.hosts.is_empty() {
                        true => println!("secret {name} set for {users}{kept}: parked, sent to no host"),
                        false => println!("secret {name} set for {users}{kept}, toward {}", set.hosts.join(", ")),
                    }
                }
                // an app's code is its editors', and anyone shared with can run its operations (FIN-1277)
                for a in &set.apps {
                    if is_conn {
                        println!("Anyone with access to {} can run its operations using this lent account, and editors can change its code.", a.app);
                    } else {
                        println!("Anyone who can edit {} can make it use this key.", a.app);
                    }
                }
            }
            VaultCmd::List if c.agent().is_some() => vault_list_usable(&c, j)?,
            VaultCmd::List => {
                let v: fragment_proto::vault::SecretList = c.call_as(c.get("/api/vault")?)?;
                json_exit(j, &v);
                for s in &v.secrets {
                    // a connected account's state is its connection's (Settings → Connections)
                    let to = if let Some(ref conn) = s.connection {
                        match &conn.account {
                            Some(id) => format!("connection:{}/{id}", conn.provider),
                            None => format!("connection:{}", conn.provider),
                        }
                    } else if s.hosts.is_empty() {
                        "(parked)".to_string()
                    } else {
                        s.hosts.join(" ")
                    };
                    let users = s.agents.iter().cloned().chain(s.apps.iter().map(|a| format!("{}={}", a.app, a.key))).collect::<Vec<_>>().join(" ");
                    println!("{}  {}  for {}", s.name, to, users);
                }
            }
            VaultCmd::Rm { name } => {
                let v: fragment_proto::vault::SecretRemoved = c.call_as(c.delete(&format!("/api/vault/{name}"))?)?;
                json_exit(j, &v);
                println!("{}", if v.removed { format!("secret {name} removed") } else { format!("no secret {name}") });
            }
            VaultCmd::Ask { name, why, hosts, no_wait, replace } => vault_ask(&c, j, fragment_proto::vault::AskSecret { name, why, hosts, replace }, no_wait)?,
            VaultCmd::Wait { id } => vault_wait(&c, j, &id)?,
        },
        Cmd::Inbox { name, payload, source } => {
            let token = from_env_or_stdin(INBOX_TOKEN_ENV, "inbox token")?;
            let payload_v: Value = serde_json::from_str(&payload).unwrap_or(Value::String(payload));
            // inbox is token-gated, no nostr signature; the token goes in a
            // header, out of the URL a log or proxy keeps
            let url = format!("{}/api/f/{}/inbox", c.host, name);
            let body = serde_json::to_vec(&json!({ "source": source, "payload": payload_v }))?;
            let mut req = reqwest::blocking::Client::new().post(&url).body(body).header("content-type", "application/json").header(INBOX_TOKEN_HEADER, token);
            // a computer's egress answers only a request that names its agent
            if let Some(mode) = c.agent() {
                req = req.header(api::AGENT_HEADER, &mode.agent);
            }
            let resp = req.send()?;
            let resp = api::Resp { status: resp.status().as_u16(), body: api::owned(resp.bytes()?), fragment_ref: None };
            let v = c.call(resp)?;
            json_exit(j, &v);
            println!("{}", serde_json::to_string(&v)?);
        }
        Cmd::Open { name } => {
            let v: FragmentStatus = c.call_as(c.get(&format!("/api/f/{name}/status"))?)?;
            let canon = &v.urls.canonical;
            // what opens it for someone not in it: a link fragment's share
            // link, its owner's to give; a public one's address; a members
            // one has none (its `?view=` opens nothing, as its sheet says)
            let link = match (v.visibility, v.view_token.as_deref()) {
                (Visibility::Public, _) => Some(canon.clone()),
                (Visibility::Link, Some(token)) => Some(format!("{canon}?view={token}")),
                (Visibility::Link, None) | (Visibility::Members, _) => None,
            };
            let webhook = format!("{}/api/f/{}/inbox?t={}", inbox_of(&c, &v), v.name, v.inbox_token.as_deref().unwrap_or(""));
            json_exit(j, &json!({ "canonical": canon, "shareLink": link, "webhookUrl": webhook }));
            println!("address:     {canon}   (opens it for the people in it)");
            match (&link, v.visibility) {
                (Some(link), _) => println!("share link:  {link}"),
                (None, Visibility::Link) => println!("share link:  its owner's to give: ask them, or ask them to add you by email"),
                // a private home shares nothing beyond its members: no link to make
                (None, _) if v.members_only_here => println!("share link:  none: nothing here is shared beyond its members (`fragment members add {name} <email>` adds someone)"),
                (None, _) => println!("share link:  none: it is members only (`fragment visibility {name} link` makes one work)"),
            }
            println!("webhook URL: {webhook}");
        }
        Cmd::Members { sub } => match sub {
            MembersCmd::List { name } => {
                let v: MemberList = c.call_as(c.get(&format!("/api/f/{name}/members"))?)?;
                json_exit(j, &v);
                for m in &v.members {
                    // an agent's owner, named with what it is
                    let owned = match (&m.owner, m.kind) {
                        (Some(o), Some(kind)) => format!("\t{} of {o}", kind.as_str()),
                        (Some(o), None) => format!("\towned by {o}"),
                        (None, _) => String::new(),
                    };
                    // a person by their email too, to the owner and their agent (decision 48)
                    let email = m.email.as_deref().map(|e| format!("\t{e}")).unwrap_or_default();
                    println!("{}\t{}{email}{owned}", m.role.as_str(), m.principal);
                }
            }
            MembersCmd::Add { name, who, role } => {
                let role = fragment_proto::Role::parse(&role).ok_or_else(|| usage(format!("--role is viewer or editor, not {role:?}")))?;
                let v: Member = match auth::member_of(&who)? {
                    auth::Member::Email(email) => {
                        // read before the invite, so a failed read invites no one:
                        // whether they can talk to the owner's agent there (a chat
                        // it is in; Paul, 2026-10-23 and 10-24)
                        let st: FragmentStatus = c.call_as(c.get(&format!("/api/f/{name}/status"))?)?;
                        let warns = match st.kind {
                            fragment_proto::FragmentKind::Chat => {
                                let members: MemberList = c.call_as(c.get(&format!("/api/f/{name}/members"))?)?;
                                fragment_core::permit::talks_to_owners_agent(st.kind, &members.members)
                            }
                            _ => false,
                        };
                        let body = fragment_proto::CreateInvite { email: email.clone(), role };
                        match c.call_as::<Shared>(c.post_json(&format!("/api/f/{name}/invites"), &body)?)? {
                            Shared::Member(m) => m,
                            Shared::Invited(i) => {
                                json_exit(j, &Shared::Invited(i.clone()));
                                let expires_s = u64::try_from(i.expires_at / 1000).unwrap_or(0);
                                // mailed, unless the platform sends no mail (a self-hosted box)
                                println!("invited {email} as {} on {name}: it waits for them, signed in as {email}, and they are in once they accept it", i.role.as_str());
                                println!("  it waits until {}; `fragment invite revoke {name} {email}` takes it back", chrono_like(expires_s));
                                if warns {
                                    println!("  {}", fragment_core::permit::asked_here("your agent"));
                                }
                                return Ok(());
                            }
                        }
                    }
                    auth::Member::Npub(npub) => c.call_as(c.put_bytes(&format!("/api/f/{name}/members/{npub}"), serde_json::to_vec(&fragment_proto::SetRole { role })?)?)?,
                };
                json_exit(j, &v);
                println!("{} is now {} on {name}", v.principal, v.role.as_str());
                if let Some(owner) = &v.owner {
                    println!("  an agent: its owner {owner} can read {name} too");
                }
            }
            MembersCmd::Role { name, who, role } => {
                let role = fragment_proto::Role::parse(&role).ok_or_else(|| usage(format!("a role is viewer or editor, not {role:?}")))?;
                let who = auth::member_of(&who)?;
                let v: Member = c.call_as(c.put_bytes(&format!("/api/f/{name}/members/{who}"), serde_json::to_vec(&fragment_proto::SetRole { role })?)?)?;
                json_exit(j, &v);
                println!("{} is now {} on {name}", v.principal, v.role.as_str());
            }
            MembersCmd::Rm { name, who } => {
                let who = auth::member_of(&who)?;
                let v = c.call(c.delete(&format!("/api/f/{name}/members/{who}"))?)?;
                json_exit(j, &v);
                println!("removed {who} from {name}");
            }
            MembersCmd::Leave { name } => {
                let v = c.call(c.delete(&format!("/api/f/{name}/members/me"))?)?;
                json_exit(j, &v);
                println!("left {name}");
            }
        },
        Cmd::Invite { sub } => match sub {
            InviteCmd::List { name } => {
                let v: InviteList = c.call_as(c.get(&format!("/api/f/{name}/invites"))?)?;
                json_exit(j, &v);
                for i in &v.invites {
                    let expires_s = u64::try_from(i.expires_at / 1000).unwrap_or(0);
                    println!("{}\t{}\texpires {}", i.email, i.role.as_str(), chrono_like(expires_s));
                }
            }
            InviteCmd::Revoke { name, email } => {
                let email = email.trim().to_ascii_lowercase();
                let v = c.call(c.delete(&format!("/api/f/{name}/invites/{email}"))?)?;
                json_exit(j, &v);
                println!("revoked the invite waiting on {email}");
            }
        },
        Cmd::Invites { sub } => {
            let waiting: fragment_proto::InvitesWaiting = c.call_as(c.get("/api/invites")?)?;
            let Some(sub) = sub else {
                json_exit(j, &waiting);
                if waiting.invites.is_empty() {
                    println!("no invites wait for a yes");
                }
                for i in &waiting.invites {
                    let expires_s = u64::try_from(i.expires_at / 1000).unwrap_or(0);
                    let from = i.from.as_deref().unwrap_or("someone");
                    println!("{}\t{}\t{}\tfrom {from}, to {}, until {}", i.fragment, i.role.as_str(), i.title, i.email, chrono_like(expires_s));
                }
                return Ok(());
            };
            let (name, yes) = match &sub {
                InvitesCmd::Accept { name } => (name, true),
                InvitesCmd::Decline { name } => (name, false),
            };
            // a name in full, or the label of one invite waiting
            let label = |f: &str| fragment_proto::split_fragment_name(f).map(|(l, _)| l.to_string());
            let named: Vec<&str> = waiting.invites.iter().map(|i| i.fragment.as_str()).filter(|f| *f == name.as_str() || label(f).as_deref() == Some(name.as_str())).collect();
            let full = match named.as_slice() {
                [one] => one.to_string(),
                [] => return Err(anyhow::Error::new(CodedError { code: Code::NotFound, msg: format!("no invite waits for a yes on {name} (`fragment invites` lists them)") })),
                _ => return Err(usage(format!("several invites wait on fragments labeled {name}: name one in full ({})", named.join(", ")))),
            };
            let v = c.call(c.post_json(&format!("/api/invites/{full}/{}", if yes { "accept" } else { "decline" }), &serde_json::json!({}))?)?;
            json_exit(j, &v);
            match yes {
                true => println!("accepted: {full} is shared with you now, as {}", v["role"].as_str().unwrap_or("?")),
                false => println!("declined the invite to {full}"),
            }
        }
        Cmd::Owner { sub } => {
            use fragment_proto::owner::{AppOwner, MoveTo};
            let (name, owned) = match sub {
                OwnerCmd::Show { name } => {
                    let o: AppOwner = c.call_as(c.get(&format!("/api/f/{name}/owner"))?)?;
                    (name, o)
                }
                OwnerCmd::Move { name, org, to } => {
                    let to = match (org, to) {
                        (_, Some(email)) => MoveTo::Person { email: email.trim().to_ascii_lowercase() },
                        (true, None) => {
                            let o: AppOwner = c.call_as(c.get(&format!("/api/f/{name}/owner"))?)?;
                            let Some(org) = o.your_org.clone() else {
                                // asked outright: why, as the seat says it
                                // (an unread seat says only what the app does)
                                let seat = c.get("/api/seat").and_then(|r| c.call(r)).ok();
                                let why = seat.as_ref().and_then(|s| s["cantMove"].as_str());
                                return Err(usage(no_org_move(&name, &o, why)));
                            };
                            MoveTo::Org { id: org.id }
                        }
                        (false, None) => return Err(usage("Use --org or --to <email>.")),
                    };
                    let o: AppOwner = c.call_as(c.post_json(&format!("/api/f/{name}/owner"), &to)?)?;
                    (name, o)
                }
                OwnerCmd::Withdraw { name } => {
                    let o: AppOwner = c.call_as(c.delete(&format!("/api/f/{name}/owner/move"))?)?;
                    (name, o)
                }
            };
            json_exit(j, &owned);
            println!("{name}\nOwner: {}", owner_label(&owned.owner));
            if let Some(m) = &owned.moving {
                println!("Waiting for {}", owner_label(&m.to));
            }
        }
        Cmd::Moves { sub } => {
            let Some(sub) = sub else {
                let waiting: fragment_proto::owner::MovesWaiting = c.call_as(c.get("/api/moves")?)?;
                json_exit(j, &waiting);
                if waiting.moves.is_empty() {
                    println!("No pending offers.");
                }
                for m in &waiting.moves {
                    println!("{}\t{}\t{}\t{} → {}", m.id, m.fragment, m.title, owner_label(&m.from), owner_label(&m.to));
                }
                return Ok(());
            };
            let (offer, yes) = match &sub {
                MovesCmd::Accept { offer } => (offer, true),
                MovesCmd::Decline { offer } => (offer, false),
            };
            let v: fragment_proto::owner::MoveAnswered = c.call_as(c.post_json(&format!("/api/moves/{offer}/{}", if yes { "accept" } else { "decline" }), &serde_json::json!({}))?)?;
            json_exit(j, &v);
            let name = v.fragment;
            match &v.owner {
                Some(owner) => println!("{} now owns {name}.", owner_label(owner)),
                None => println!("Declined the offer for {name}."),
            }
        }
        Cmd::Call { name, op, input, id } => {
            let input = match (input.as_str(), input.strip_prefix('@')) {
                ("-", _) => std::io::read_to_string(std::io::stdin()).map_err(|e| usage(format!("--input -: reading stdin: {e}")))?,
                (_, Some(path)) => std::fs::read_to_string(path).map_err(|e| usage(format!("--input @{path}: {e}")))?,
                _ => input,
            };
            let input: Value = serde_json::from_str(&input).map_err(|e| usage(format!("--input must be JSON: {e}")))?;
            let id = id.unwrap_or_else(|| format!("cli-{:016x}", rand::random::<u64>()));
            // the id makes the call safe to send again: it is retried like a
            // read, and a failure names it, so a retry by hand replays it too
            let call = fragment_proto::OpCall { id: id.clone(), input };
            let v: OpResult = c
                .post_json_by_id(&format!("/api/f/{name}/ops/{op}"), &call)
                .and_then(|r| c.call_as(r))
                .map_err(|e| e.context(CallId::call(&id)))?;
            json_exit(j, &json!({ "id": id, "result": v.result, "replayed": v.replayed }));
            println!("{}", serde_json::to_string_pretty(&v.result)?);
            if v.replayed {
                eprintln!("(replayed: operation {id} had already run)");
            }
        }
        Cmd::Quote { items } => {
            let asked = quote::parse(&items).map_err(usage)?;
            let answer = quote::quote(&c, asked.clone())?;
            json_exit(j, &answer);
            for line in quote::said(&asked, &answer) {
                println!("{line}");
            }
        }
        Cmd::Search { query, fragments, all, limit, mode, fields, after, before } => {
            let fragments = match all {
                true => {
                    let (names, left) = search::all(&c.call_as(c.get("/api/fragments")?)?);
                    if names.is_empty() {
                        return Err(usage("--all found no brain or Session Archive of yours to search: name some with --in"));
                    }
                    if left > 0 {
                        eprintln!("(searching the first {} by name; {left} more left out: name them with --in)", names.len());
                    }
                    names
                }
                false => fragments,
            };
            let mode = mode.map(|m| serde_json::from_value(json!(m)).expect("clap took one of the modes"));
            let asked = search::across(query, fragments, limit, mode, &fields, after, before).map_err(usage)?;
            let answer = search::search(&c, asked)?;
            json_exit(j, &answer);
            search::print(&answer);
        }
        Cmd::Blob { sub: BlobCmd::Put { name, file } } => {
            let bytes = std::fs::read(&file).with_context(|| format!("reading {}", file.display()))?;
            let sha = fragment_core::blob::sha256_hex(&bytes);
            let kind = fragment_core::site::mime_for_path(&file.to_string_lossy());
            let path = format!("/api/f/{name}/blobs/{sha}");
            let v = c.call(c.put_blob(&path, bytes, Some(kind))?)?;
            json_exit(j, &v);
            println!("{sha}");
        }
        Cmd::Offload { path, into, back } => match (into, back) {
            (Some(into), false) => {
                let moved = offload::offload(&c, &path, &into)?;
                json_exit(j, &moved);
                offload::print(&moved);
            }
            (None, true) => {
                let back = offload::back(&c, &path)?;
                json_exit(j, &back);
                offload::print_back(&back);
            }
            _ => unreachable!("clap requires --into or --back, never both"),
        },
        Cmd::Mcp { name, write } => {
            // stdout carries the protocol's messages and nothing else
            mcp::serve(&c, name.as_deref(), write, std::io::stdin().lock(), std::io::stdout().lock())?;
        }
        Cmd::Waiting { sub: None, whom } => {
            let waits = waiting::list(&c, whom.as_deref())?;
            json_exit(j, &json!({ "waiting": waits }));
            if waits.is_empty() {
                println!("nothing is waiting for you");
            }
            for w in &waits {
                println!("{}\t{}\t{}\t{}", w.fragment, w.channel, w.seq, w.title);
                if let Some(text) = &w.text {
                    println!("  {text}");
                }
                match w.answers.is_empty() {
                    true => println!("  answers: none (its record is gone: whoever asked can take it back)"),
                    false => println!("  answers: {}", w.answers.join(" | ")),
                }
            }
        }
        Cmd::Waiting { sub: Some(WaitingCmd::Answer { name, channel, seq, answer }), whom } => {
            if whom.is_some() {
                return Err(usage("only the person a wait asks can answer it, themselves: run this without --for"));
            }
            let v = waiting::answer(&c, &name, &channel, seq, &answer)?;
            json_exit(j, &json!({ "record": v.record, "replayed": v.replayed }));
            println!("answered {name} {channel}/{seq}: {answer}{}", if v.replayed { " (already)" } else { "" });
        }
        Cmd::Post { name, channel, body, id } => {
            let body: Value = serde_json::from_str(&body).map_err(|e| usage(format!("--body must be JSON: {e}")))?;
            let id = id.unwrap_or_else(|| format!("cli-{:016x}", rand::random::<u64>()));
            // the id makes the post safe to send again, as a call's does
            let post = fragment_proto::PostRecord { id: id.clone(), body };
            let v: Posted = c
                .post_json_by_id(&format!("/api/f/{name}/channels/{channel}"), &post)
                .and_then(|r| c.call_as(r))
                .map_err(|e| e.context(CallId::post(&id)))?;
            json_exit(j, &json!({ "id": id, "record": v.record, "replayed": v.replayed }));
            println!("{}", serde_json::to_string(&v.record)?);
            if v.replayed {
                eprintln!("(replayed: post {id} had already appended this record)");
            }
        }
        Cmd::Ask { agent, text, chat, wait, return_to, id } => {
            let id = id.unwrap_or_else(|| format!("ask-{:016x}", rand::random::<u64>()));
            let v = ask::ask(&c, &agent, &text, chat.as_deref(), wait, return_to.as_deref(), id)?;
            json_exit(j, &v);
            println!("asked {} in {} (record {})", v.asked.shown(), v.chat, v.record["seq"]);
            for who in &v.added {
                println!("  added {who} to {} as an editor", v.chat);
            }
            if v.replayed {
                eprintln!("(replayed: this question was posted before)");
            }
            match (&v.answer, v.waited_s) {
                (Some(a), _) => {
                    match (a.outcome.as_str(), &a.error) {
                        ("idle", _) => println!("{} answered:", v.asked.shown()),
                        (outcome, Some(why)) => println!("{} could not answer ({outcome}): {why}", v.asked.shown()),
                        (outcome, None) => println!("{}'s turn ended {outcome}:", v.asked.shown()),
                    }
                    for r in &a.replies {
                        println!("{}", r.text);
                        if r.attachments > 0 {
                            println!("  ({} file{} in the chat)", r.attachments, if r.attachments == 1 { "" } else { "s" });
                        }
                    }
                }
                (None, Some(s)) => println!("no answer in {s} s: it comes in {} (`fragment channel {} chat --after {}`)", v.chat, v.chat, v.record["seq"]),
                (None, None) => match &v.return_to {
                    Some(home) => println!("its answer comes back to {home} as a new turn of yours once {} is done", v.asked.shown()),
                    None => println!("its answer comes in {} (`--wait` waits for it)", v.chat),
                },
            }
        }
        Cmd::Channel { name, channel: None, .. } => {
            let v = c.call(c.get(&format!("/api/f/{name}/channels"))?)?;
            json_exit(j, &v);
            for ch in v["channels"].as_array().cloned().unwrap_or_default() {
                let signed_in = if ch["signedIn"] == true { " (signed in)" } else { "" };
                let post = ch["post"].as_str().map(|p| format!(", {p} posts{signed_in}")).unwrap_or_default();
                println!("{}\t{}{post}\t{} records", ch["name"].as_str().unwrap_or(""), ch["read"].as_str().unwrap_or(""), ch["seq"]);
            }
        }
        Cmd::Channel { name, channel: Some(channel), after, follow } => {
            if follow {
                if j {
                    return Err(usage("--follow streams JSON lines; --json does not apply"));
                }
                // the live socket takes a name in full (`todo--k3x9`)
                let name = c.fragment(&name)?;
                watch::follow_channel(&c, &name, &channel, after)?;
                return Ok(());
            }
            let v: ChannelPage = c.call_as(c.get(&format!("/api/f/{name}/channels/{channel}?after={after}"))?)?;
            json_exit(j, &v);
            for r in &v.records {
                println!("{}", serde_json::to_string(r)?);
            }
        }
        Cmd::Agent { agent, name, picture, no_picture } => {
            let Some(agent) = agent.or_else(|| c.agent().map(|m| m.agent.clone())) else {
                return Err(usage("name the agent fragment: `fragment agent juniper--k3x9 --name Frank`"));
            };
            let changed = agent_face(&c, &agent, name.as_deref(), picture.as_deref(), no_picture)?;
            // as its list says it: the platform's face of it
            let list: FragmentList = c.call_as(c.get("/api/fragments")?)?;
            let row = list.fragments.into_iter().find(|f| f.name == agent);
            let shown_name = name.unwrap_or_else(|| fragment_core::face::agent_name(row.as_ref().and_then(|r| r.title.as_deref()), &agent).to_string());
            let shown_picture = if changed { None } else { row.and_then(|r| r.picture) };
            json_exit(j, &json!({ "agent": agent, "name": shown_name, "picture": shown_picture, "changed": changed }));
            println!("{agent}: {shown_name}");
            match (&picture, no_picture, shown_picture) {
                (Some(p), _, _) => println!("picture: {} (it shows everywhere within seconds)", p.display()),
                (None, true, _) => println!("no picture"),
                (None, false, Some(url)) => println!("picture: {url}"),
                (None, false, None) if !changed => println!("no picture"),
                _ => {}
            }
        }
        Cmd::Comment { sub } => match sub {
            CommentCmd::List { app, all } => {
                let v: fragment_proto::CommentList = c.call_as(c.get(&format!("/api/f/{app}/comments"))?)?;
                json_exit(j, &v);
                print_comments(&v, all);
            }
            CommentCmd::Add { app, text, on, page } => {
                let page = if page.starts_with('/') { page } else { format!("/{page}") };
                let target = fragment_proto::CommentTarget { path: page, selector: on, tag: String::new(), text: String::new(), html: String::new(), width: 0, height: 0, viewport: 0, at_x: None, at_y: None, at_w: None, at_h: None };
                let body = fragment_proto::AddComment { text, target: Some(target), reply_to: None };
                let v: fragment_proto::Comment = c.call_as(c.post_json(&format!("/api/f/{app}/comments"), &body)?)?;
                json_exit(j, &v);
                println!("commented on {app}: #{}", v.id);
            }
            CommentCmd::Reply { app, id, text } => {
                let body = fragment_proto::AddComment { text, target: None, reply_to: Some(id) };
                let v: fragment_proto::Comment = c.call_as(c.post_json(&format!("/api/f/{app}/comments"), &body)?)?;
                json_exit(j, &v);
                println!("replied to #{id} on {app}: #{}", v.id);
            }
            CommentCmd::Resolve { app, id } => set_comment(&c, j, &app, id, true)?,
            CommentCmd::Reopen { app, id } => set_comment(&c, j, &app, id, false)?,
            CommentCmd::Rm { app, id } => {
                let v = c.call(c.delete(&format!("/api/f/{app}/comments/{id}"))?)?;
                json_exit(j, &v);
                println!("deleted comment #{id} from {app}");
            }
        },
        Cmd::Schedule { sub } => match sub {
            ScheduleCmd::Add(args) => {
                let ScheduleAddArgs { fragment, cron, channel, record, routine, chat, new_chat, when_fragment, when_op, when_field, when_input } = *args;
                let fragment = schedule_fragment(c.agent(), fragment, "add")?;
                let when = match (when_op, when_field) {
                    (Some(op), Some(field)) => {
                        let target = match when_fragment {
                            Some(f) => Some(c.fragment(&f)?),
                            None => None,
                        };
                        let input = match when_input {
                            Some(raw) => Some(serde_json::from_str(&raw).map_err(|e| usage(format!("--when-input must be JSON: {e}")))?),
                            None => None,
                        };
                        Some(fragment_proto::ScheduleWhen { fragment: target, op, input, field })
                    }
                    _ => None,
                };
                let existing_chat = chat.map(|ch| c.fragment(&ch)).transpose()?;
                // Validate cron/channel/record before creating any `--new-chat`
                // fragment so invalid arguments never leave orphan chats behind.
                let preview_chat = existing_chat.clone().or_else(|| new_chat.as_ref().map(|_| "routine-chat--a2b3".to_string()));
                let (preview_ch, preview_rec) = scheduled_record(channel.clone(), record.clone(), routine.clone(), preview_chat)?;
                fragment_core::schedule::check(&fragment_proto::AddSchedule {
                    cron: cron.clone(),
                    channel: preview_ch,
                    record: preview_rec,
                    when: when.clone(),
                })
                .map_err(schedule_refusal)?;
                let created_chat = match new_chat {
                    Some(title) => Some(create_routine_chat(&c, &fragment, &title)?),
                    None => None,
                };
                let resolved_chat = existing_chat.or_else(|| created_chat.clone());
                let (channel, record) = scheduled_record(channel, record, routine, resolved_chat.clone())?;
                let v: fragment_proto::ScheduleAdded = c
                    .post_json(&format!("/api/f/{fragment}/schedules"), &fragment_proto::AddSchedule { cron, channel, record, when })
                    .and_then(|req| c.call_as(req))
                    .map_err(|e| match &created_chat {
                        Some(ch) => e.context(format!("created chat {ch}; retry with --chat {ch}")),
                        None => e,
                    })?;
                json_exit(j, &v);
                println!("{} schedule #{} on {fragment}: {}, on {}", if v.replayed { "already had" } else { "added" }, v.schedule.id, v.schedule.said, v.schedule.channel);
                if let Some(ch) = resolved_chat {
                    println!("chat {ch}");
                }
                if let Some(at) = v.schedule.next_at {
                    println!("next {}", chrono_like(at.max(0) as u64 / 1000));
                }
            }
            ScheduleCmd::Edit { args, cron, channel, record, routine, chat, new_chat, home } => {
                let (fragment, id) = fragment_and(c.agent(), args, "edit")?;
                let routine_edit = routine.is_some() || chat.is_some() || new_chat.is_some() || home;
                if !routine_edit && cron.is_none() && channel.is_none() && record.is_none() {
                    return Err(usage("say what to change: --cron, --routine, --chat, --new-chat, --home, --channel, or --record"));
                }
                let resolved_existing_chat = chat.map(|ch| c.fragment(&ch)).transpose()?;
                let mut created_chat: Option<String> = None;
                let v = if routine_edit {
                    let numeric_id: i64 = id.parse().map_err(|_| usage(format!("a schedule's id is a number, not {id:?}")))?;
                    let mut attempts = 0;
                    let edit_res: Result<Value> = loop {
                        let list: fragment_proto::ScheduleList = match c.get(&format!("/api/f/{fragment}/schedules")).and_then(|req| c.call_as(req)) {
                            Ok(l) => l,
                            Err(e) => break Err(e),
                        };
                        let Some(current) = list.schedules.into_iter().find(|s| s.id == numeric_id) else {
                            break Err(anyhow!("no schedule #{id} on {fragment}"));
                        };
                        let original_record = current.record.clone();
                        let mut obj = match current.record {
                            Value::Object(map) if map.get("kind").and_then(Value::as_str) == Some("routine") => map,
                            _ if routine.is_some() => {
                                let mut map = serde_json::Map::new();
                                map.insert("kind".into(), json!("routine"));
                                map
                            }
                            _ => break Err(usage(format!("schedule #{id} is not a routine; pass --routine or --record instead"))),
                        };
                        if let Some(ref text) = routine {
                            obj.insert("text".into(), json!(text));
                        }
                        let target_channel = if current.channel == "tasks" { None } else { Some("tasks".to_string()) };
                        // Validate merged schedule before creating `--new-chat`.
                        let mut preview = obj.clone();
                        if home {
                            preview.remove("chat");
                        } else if let Some(ref ch) = resolved_existing_chat {
                            preview.insert("chat".into(), json!(ch));
                        } else if let Some(ref ch) = created_chat {
                            preview.insert("chat".into(), json!(ch));
                        } else if new_chat.is_some() {
                            preview.insert("chat".into(), json!("routine-chat--a2b3"));
                        }
                        if let Err(e) = fragment_core::schedule::check(&fragment_proto::AddSchedule {
                            cron: cron.clone().unwrap_or_else(|| current.cron.clone()),
                            channel: target_channel.clone().unwrap_or_else(|| current.channel.clone()),
                            record: Value::Object(preview),
                            when: None,
                        }) {
                            break Err(schedule_refusal(e));
                        }
                        if home {
                            obj.remove("chat");
                        } else if let Some(ref ch) = resolved_existing_chat {
                            obj.insert("chat".into(), json!(ch));
                        } else if let Some(ref title) = new_chat {
                            let ch = match &created_chat {
                                Some(existing) => existing.clone(),
                                None => match create_routine_chat(&c, &fragment, title) {
                                    Ok(made) => {
                                        created_chat = Some(made.clone());
                                        made
                                    }
                                    Err(e) => break Err(e),
                                },
                            };
                            obj.insert("chat".into(), json!(ch));
                        }
                        let body = fragment_proto::SetSchedule {
                            paused: None,
                            cron: cron.clone(),
                            channel: target_channel,
                            record: Some(Value::Object(obj)),
                            if_record: Some(original_record),
                        };
                        let put_res = c
                            .put_json(&format!("/api/f/{fragment}/schedules/{}", encode_q(&id)), &body)
                            .and_then(|req| c.call(req));
                        match put_res {
                            Ok(v) => break Ok(v),
                            Err(e) if attempts < 2 && e.downcast_ref::<CodedError>().is_some_and(|ce| ce.code == Code::Conflict) => {
                                attempts += 1;
                                continue;
                            }
                            Err(e) => break Err(e),
                        }
                    };
                    edit_res.map_err(|e| match &created_chat {
                        Some(ch) => e.context(format!("created chat {ch}; retry with --chat {ch}")),
                        None => e,
                    })?
                } else {
                    let parsed_record = match record {
                        Some(raw) => Some(serde_json::from_str(&raw).map_err(|e| usage(format!("--record is the record's body as JSON: {e}")))?),
                        None => None,
                    };
                    let body = fragment_proto::SetSchedule { paused: None, cron, channel, record: parsed_record, if_record: None };
                    c.call(c.put_json(&format!("/api/f/{fragment}/schedules/{}", encode_q(&id)), &body)?)?
                };
                json_exit(j, &v);
                let s: fragment_proto::Schedule = serde_json::from_value(v["schedule"].clone()).map_err(|e| anyhow!("the platform's schedule: {e}"))?;
                print_schedule(&s);
            }
            ScheduleCmd::List { fragment } => {
                let fragment = schedule_fragment(c.agent(), fragment, "list")?;
                let v: fragment_proto::ScheduleList = c.call_as(c.get(&format!("/api/f/{fragment}/schedules"))?)?;
                json_exit(j, &v);
                for s in &v.schedules {
                    print_schedule(s);
                }
                if v.schedules.is_empty() {
                    println!("(no schedules)");
                }
            }
            ScheduleCmd::Fire { args, force } => {
                let (fragment, id) = fragment_and(c.agent(), args, "fire")?;
                let v: fragment_proto::ScheduleFired =
                    c.call_as(c.post_json(&format!("/api/f/{fragment}/schedules/{}/fire", encode_q(&id)), &fragment_proto::FireSchedule { force })?)?;
                json_exit(j, &v);
                if v.fired {
                    println!("fired schedule #{id} on {fragment}");
                } else {
                    println!("skipped schedule #{id} on {fragment}: {}", v.reason.as_deref().unwrap_or("guard not met"));
                }
            }
            ScheduleCmd::Rm { args } => {
                let (fragment, id) = fragment_and(c.agent(), args, "rm")?;
                let v = c.call(c.delete(&format!("/api/f/{fragment}/schedules/{}", encode_q(&id)))?)?;
                json_exit(j, &v);
                println!("removed schedule #{id} from {fragment}");
            }
            ScheduleCmd::Pause { args } => set_schedule(&c, j, args, true)?,
            ScheduleCmd::Resume { args } => set_schedule(&c, j, args, false)?,
        },
        Cmd::Visibility { name, value } => {
            let visibility = match value {
                None => c.call_as::<FragmentStatus>(c.get(&format!("/api/f/{name}/status"))?)?.visibility,
                Some(vis) => {
                    let visibility = Visibility::parse(&vis).ok_or_else(|| usage(format!("visibility is public, link, or members, not {vis:?}")))?;
                    c.call(c.put_bytes(&format!("/api/f/{name}/visibility"), serde_json::to_vec(&fragment_proto::SetVisibility { visibility })?)?)?;
                    visibility
                }
            };
            json_exit(j, &json!({ "visibility": visibility }));
            println!("{name}: {}", visibility.as_str());
        }
        Cmd::Login { .. } | Cmd::Host { .. } | Cmd::Guide | Cmd::Skill | Cmd::Checkouts { .. } | Cmd::Connection { .. } | Cmd::New { .. } | Cmd::Operator { .. } => unreachable!(),
    }
    Ok(())
}

/// A share link: the canonical URL (with its trailing slash: a path-mode
/// URL without one redirects) and the view token.
fn share_link(canonical: &str, token: &str) -> String {
    let base = if canonical.ends_with('/') { canonical.to_string() } else { format!("{canonical}/") };
    format!("{base}?view={token}")
}

/// What `fragment deploy` did.
enum Deployed {
    /// the folder's sync refused a mass deletion, so nothing moved
    Guarded(sync::Report),
    /// `changed`: whether the platform moved live (`Some(false)`: main's
    /// files were live already, so nothing changed); `None` from a
    /// platform that does not say
    Live { synced: Option<sync::Report>, live_tip: String, changed: Option<bool> },
}

/// What `fragment deploy` says when it changed nothing, so neither a
/// person nor an agent reads it as an update.
fn nothing_changed(live_tip: &str) -> String {
    format!("Nothing changed: live is still {}, which already holds main's files.", &live_tip[..12.min(live_tip.len())])
}

/// `fragment deploy`: syncs `dir` first when one is given (fragment.json
/// rides its commit, so files and machinery go live together; a pass that
/// landed nudges the cell's pins), then the platform moves live to main's
/// tip (POST …/deploy) under the fragment's plane lock: after a rollback
/// that takes two steps (docs/api.md), and no pin ever serves the files
/// live holds between them. It pins live before it answers.
fn deploy(c: &api::Client, name: &str, dir: Option<&Path>, note: Option<&str>) -> Result<Deployed> {
    let synced = match dir {
        Some(dir) => {
            let report = sync::sync_once(c, name, dir, &SyncOptions { writer_id: writer_id(c), ..Default::default() }).map_err(cs_anyhow)?;
            if report.mass_delete_guard.is_some() {
                return Ok(Deployed::Guarded(report));
            }
            Some(report)
        }
        None => None,
    };
    let v: Value = c.call_as(c.post_json(&format!("/api/f/{name}/deploy"), &json!({ "note": note }))?)?;
    let live_tip = v["live"].as_str().filter(|s| !s.is_empty()).ok_or_else(|| anyhow!("the platform's deploy named no live commit: {v}"))?.to_string();
    Ok(Deployed::Live { synced, live_tip, changed: v["changed"].as_bool() })
}

/// A fragment's status after a deploy to `live_tip`, or the refusal of
/// what it put live: the deploy installed live (or refused its code)
/// before it answered. `changed` is the deploy's: one that moved nothing
/// is not said to have moved live.
fn refused_live(c: &api::Client, name: &str, live_tip: &str, changed: Option<bool>) -> Result<FragmentStatus> {
    let st: FragmentStatus = c.call_as(c.get(&format!("/api/f/{name}/status"))?)?;
    if let Some(why) = st.code.error.as_deref().filter(|_| st.code.sha.as_deref() != Some(live_tip)) {
        let short = &live_tip[..12.min(live_tip.len())];
        let what = match changed {
            Some(false) => format!("nothing changed: live is still {short}, and the platform refused its code"),
            _ => format!("live moved to {short}, but the platform refused its code"),
        };
        return Err(anyhow::Error::new(CodedError { code: Code::InvalidRequest, msg: format!("{what}, so the last good code keeps serving: {why}") }));
    }
    Ok(st)
}

/// What `fragment agent` changes of an agent (docs/api.md, "An agent's
/// name and picture"): a new name, its face's title (its cell says it in
/// its job too); a new picture, its `avatar.png`, or none, a commit (main
/// shows it, with no deploy). Its picture is checked as the platform
/// checks it before anything is sent, so a bad file changes nothing.
/// Whether it asked for any change.
fn agent_face(c: &api::Client, agent: &str, name: Option<&str>, picture: Option<&Path>, no_picture: bool) -> Result<bool> {
    let name = name.map(str::trim);
    if name.is_some_and(|n| n.is_empty() || n.chars().count() > fragment_proto::limits::TITLE_MAX_CHARS) {
        return Err(usage(format!("a name is 1 to {} characters", fragment_proto::limits::TITLE_MAX_CHARS)));
    }
    let at = fragment_core::face::AGENT_PICTURE;
    let write = match picture {
        Some(path) => {
            let bytes = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
            fragment_core::face::check_picture(&bytes).map_err(|r| usage(r.message(&path.display().to_string())))?;
            Some(json!({ "path": at, "base64": base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &bytes) }))
        }
        None if no_picture => Some(json!({ "path": at, "delete": true })),
        None => None,
    };
    if let Some(name) = name {
        let change = fragment_proto::FaceChange { title: Some(name.to_string()), ..Default::default() };
        c.call_as::<Value>(c.put_json(&format!("/api/f/{agent}/face"), &change)?)?;
    }
    if let Some(write) = &write {
        // one key a change: its retries commit nothing twice, and a later
        // change back to this picture commits again
        let key = format!("agent-picture-{:032x}", rand::random::<u128>());
        let done = if name.is_some() { "its name was changed; its picture was not" } else { "its picture was not changed" };
        c.call_as::<Value>(c.post_json(&format!("/api/f/{agent}/files"), &json!({ "files": [write], "message": "its picture", "key": key }))?).context(done)?;
    }
    Ok(name.is_some() || write.is_some())
}

fn writer_id(c: &api::Client) -> String {
    c.writer_id()
}

/// typed sync/code.storage errors -> anyhow. CAS rejections map to the
/// stable "conflict" machine code, and a write whose answer was lost to
/// "outcome_unknown", so `--json` consumers can branch.
fn cs_anyhow(e: impl Into<crate::sync::SyncError>) -> anyhow::Error {
    let e = e.into();
    match e {
        crate::sync::SyncError::Cs(CsError::CasRejected { .. }) => anyhow::Error::new(CodedError { code: Code::Conflict, msg: e.to_string() }),
        crate::sync::SyncError::Cs(CsError::OutcomeUnknown(_)) => anyhow::Error::new(CodedError { code: Code::OutcomeUnknown, msg: e.to_string() }),
        // the host's refusal keeps its code (a viewer's sync is forbidden)
        crate::sync::SyncError::Cs(CsError::Host(refused)) | crate::sync::SyncError::Host(refused) => anyhow::Error::new(refused),
        crate::sync::SyncError::Refused(folder) => anyhow::Error::new(CodedError::from(folder)),
        other => anyhow!("{other}"),
    }
}

/// unix seconds -> "YYYY-MM-DD HH:MM:SSZ" (UTC)
fn chrono_like(secs: u64) -> String {
    let (y, m, d) = fragment_core::cron::civil((secs / 86_400) as i64);
    format!("{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02}Z", secs % 86_400 / 3600, secs % 3600 / 60, secs % 60)
}

/// Writes a template's files into `dir`, never over a file that exists:
/// the paths it wrote, and how many it left alone.
fn scaffold(dir: &Path, tpl_name: &str) -> Result<(Vec<&'static str>, usize)> {
    let t = TEMPLATES.iter().find(|t| t.name == tpl_name).ok_or_else(|| usage(format!("unknown template '{tpl_name}' (use `fragment new --list`)")))?;
    if dir.exists() && !dir.is_dir() {
        anyhow::bail!("{} exists and is not a directory", dir.display());
    }
    let (mut created, mut skipped) = (Vec::new(), 0);
    for f in t.files {
        let target = dir.join(f.path);
        if target.exists() {
            skipped += 1;
            continue;
        }
        std::fs::create_dir_all(target.parent().unwrap_or(dir))?;
        std::fs::write(&target, f.bytes)?;
        created.push(f.path);
    }
    if created.contains(&"fragment.json") {
        let path = dir.join("fragment.json");
        let mut manifest: Value = serde_json::from_slice(&std::fs::read(&path)?)?;
        let resolved = dir.canonicalize()?;
        let label = resolved.file_name().and_then(|n| n.to_str()).unwrap_or(tpl_name);
        apps::set_title(&mut manifest, &apps::default_title(label))?;
        std::fs::write(path, serde_json::to_vec_pretty(&manifest)?)?;
    }
    Ok((created, skipped))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Goal: `fragment owner move NAME --org` the server offers no org for
    /// says why, as no retry changes it: the app is the org's already, or
    /// its owner is alone in theirs (or in none).
    #[test]
    fn a_move_to_no_org_says_why() {
        use fragment_proto::owner::{AppOwner, OwnerRef};
        let of = |owner: OwnerRef| AppOwner { owner, moving: None, your_org: None };
        let org = OwnerRef::Org { id: "org-1".into(), name: Some("Acme".into()) };
        assert_eq!(no_org_move("wiki", &of(org.clone()), None), "wiki belongs to Acme already.");
        assert_eq!(no_org_move("wiki", &of(org), Some("Your org can't pay for apps yet.")), "wiki belongs to Acme already.");
        let person = || OwnerRef::Person { id: "npub1x".into(), email: Some("a@x.test".into()) };
        assert!(no_org_move("wiki", &of(person()), None).contains("into an org with someone else in it"));
        // their org takes no app now: the seat's reason, as it said it
        let poor = no_org_move("wiki", &of(person()), Some("Your org can't pay for apps yet."));
        assert!(poor.starts_with("You can’t move wiki to your org yet.") && poor.ends_with("Your org can't pay for apps yet."), "{poor}");
    }

    /// Goal: login's opener is started, not waited for: one that never
    /// returns (a browser `xdg-open` ran in the foreground) costs nothing.
    /// Invalid: no opener at all is an error, never a panic.
    #[test]
    fn the_link_opens_without_waiting_for_the_browser() {
        let t0 = std::time::Instant::now();
        let mut browser = open_link("sleep", "30").expect("sleep runs");
        assert!(t0.elapsed() < std::time::Duration::from_secs(5), "waited {:?} for the opener", t0.elapsed());
        assert!(browser.try_wait().expect("its state").is_none(), "the opener still runs, ours to leave");
        browser.kill().expect("killed");
        browser.wait().expect("reaped");
        assert!(open_link("/nonexistent/xdg-open", "https://x.test").is_err());
    }

    /// An org named as `orgs` prints it, or as its ledger is named; any
    /// other name is a usage error, never a call. A credit with no
    /// reference is refused.
    #[test]
    fn an_org_is_named_by_its_id() {
        assert_eq!(org_id("org-0123456789abcdef").unwrap(), "org-0123456789abcdef");
        assert_eq!(org_id("org:org-0123456789abcdef").unwrap(), "org-0123456789abcdef");
        for bad in ["org-xyz", "org:", "npub1abc", "", "org:org-0123456789ABCDEF"] {
            assert_eq!(code_of(org_id(bad)), Code::InvalidUsage, "{bad:?}");
        }
        // an org's credit names its reference, so a retry credits it once
        let parses = |args: &[&str]| Cli::try_parse_from(args.iter().copied()).is_ok();
        assert!(parses(&["fragment", "operator", "credit", "org-0123456789abcdef", "5", "--why", "an invoice", "--id", "inv-12"]));
        assert!(!parses(&["fragment", "operator", "credit", "org-0123456789abcdef", "5", "--why", "an invoice"]));
    }

    fn code_of(r: Result<impl std::fmt::Debug>) -> Code {
        classify_err(&r.expect_err("a failure"))
    }

    /// Goal: `fragment schedule`'s fragment and record. Valid: a fragment
    /// named, an agent on a computer leaving its own out, a record as
    /// given, and an agent's routine on its `tasks`. Invalid: no fragment
    /// named off a computer, nothing to append, a record that is no JSON
    /// (each invalid_usage, saying how).
    #[test]
    fn a_schedule_names_its_fragment_and_its_record() {
        let words = |w: &[&str]| w.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let some = |s: &str| Some(s.to_string());
        let on_computer = api::AgentMode { agent: "juniper--k3x9".into(), acting_for: None };
        assert_eq!(schedule_fragment(None, some("todo--k3x9"), "add").unwrap(), "todo--k3x9");
        assert_eq!(schedule_fragment(Some(&on_computer), None, "add").unwrap(), "juniper--k3x9", "an agent's own");
        assert_eq!(schedule_fragment(Some(&on_computer), some("todo--k3x9"), "add").unwrap(), "todo--k3x9", "a name given wins");
        assert_eq!(fragment_and(Some(&on_computer), words(&["3"]), "rm").unwrap(), ("juniper--k3x9".into(), "3".into()));
        assert_eq!(fragment_and(None, words(&["todo--k3x9", "3"]), "rm").unwrap(), ("todo--k3x9".into(), "3".into()));
        assert_eq!(scheduled_record(some("pings"), some(r#"{"n":1}"#), None, None).unwrap(), ("pings".into(), json!({ "n": 1 })));
        assert_eq!(
            scheduled_record(None, None, some("water the plants"), some("talk--k3x9")).unwrap(),
            ("tasks".into(), json!({ "kind": "routine", "text": "water the plants", "chat": "talk--k3x9" }))
        );
        assert_eq!(
            scheduled_record(None, None, some("remind me to call mom"), None).unwrap(),
            ("tasks".into(), json!({ "kind": "routine", "text": "remind me to call mom" })),
            "no --chat: its owner's home, as it fires"
        );
        assert_eq!(code_of(scheduled_record(some("pings"), some(r#"{"n":1}"#), some("both"), None)), Code::InvalidUsage, "a record and a routine at once");
        let alone = schedule_fragment(None, None, "list");
        assert!(alone.as_ref().is_err_and(|e| e.to_string().contains("name the fragment")), "{alone:?}");
        assert_eq!(code_of(alone), Code::InvalidUsage);
        assert_eq!(code_of(fragment_and(None, vec![], "rm")), Code::InvalidUsage);
        assert_eq!(code_of(fragment_and(None, words(&["a--k3x9", "b", "c"]), "rm")), Code::InvalidUsage);
        assert_eq!(code_of(scheduled_record(None, None, None, None)), Code::InvalidUsage);
        assert_eq!(code_of(scheduled_record(some("pings"), some("{not json"), None, None)), Code::InvalidUsage);
    }

    /// Goal (FIN-1081): local schedule preflight preserves the platform error
    /// contract (`invalid_request`, `too_large`, `forbidden` with exit status 1)
    /// rather than downgrading refusals to `invalid_usage` (exit 2).
    #[test]
    fn schedule_preflight_preserves_refusal_codes_and_exit_status() {
        let check_case = |cron: &str, channel: &str, record: Value, want_code: Code, want_json: &str| {
            let err = fragment_core::schedule::check(&fragment_proto::AddSchedule {
                cron: cron.into(),
                channel: channel.into(),
                record,
                when: None,
            })
            .map_err(schedule_refusal)
            .expect_err("must refuse");
            let code = classify_err(&err);
            assert_eq!(code, want_code);
            assert_eq!(code.as_str(), want_json);
            assert_eq!(code.exit_status(), 1);
        };
        check_case("*/5 * * * *", "tasks", json!({ "kind": "routine", "text": "look again" }), Code::InvalidRequest, "invalid_request");
        let huge = "x".repeat(fragment_proto::limits::RECORD_SCHEDULE_BODY_MAX_BYTES + 1);
        check_case("0 9 * * *", "tasks", json!({ "kind": "routine", "text": huge }), Code::TooLarge, "too_large");
        check_case("0 9 * * *", "chat", json!({ "text": "hi", "relayed": { "via": "telegram" } }), Code::Forbidden, "forbidden");
    }

    /// Goal: the agent mode is on only when the computer names an agent, and
    /// says exactly what is wrong otherwise. Valid: an agent, alone or acting
    /// for an identity. Invalid: a name that is no agent fragment's, a `for`
    /// that is no identity, a `for` with no agent.
    #[test]
    fn the_agent_mode_reads_what_the_computer_names() {
        let s = |v: &str| Some(v.to_string());
        assert_eq!(agent_mode_of(None, None).unwrap(), None, "no agent: this machine's key signs");
        assert_eq!(agent_mode_of(s(""), s("  ")).unwrap(), None, "empty is unset");
        assert_eq!(agent_mode_of(s("juniper--k3x9"), None).unwrap(), Some(api::AgentMode { agent: "juniper--k3x9".into(), acting_for: None }));
        let id = "npub180cvv07tjdrrgpa0j7j7tmnyl2yr6yr7l8j4s3evf6u64th6gkwsyjh6w6";
        assert_eq!(agent_mode_of(s(" juniper--k3x9 "), s(id)).unwrap(), Some(api::AgentMode { agent: "juniper--k3x9".into(), acting_for: s(id) }));
        for bad in ["juniper", "Juniper--K3X9", "a/b--k3x9", "juniper--k3x9?for=x", "juniper.paul"] {
            assert_eq!(code_of(agent_mode_of(s(bad), None)), Code::InvalidUsage, "{bad}");
        }
        for bad in ["paul", "npub1", "id:0123456789abcdef0123456789abcdef", "NPUB180CVV07TJDRRGPA0J7J7TMNYL2YR6YR7L8J4S3EVF6U64TH6GKWSYJH6W6", "npub1paul&x=1", "3bf0c63fcb93463407af97a5e5ee64fa883d107ef9e558472c4eb9aaaefa459d"] {
            assert_eq!(code_of(agent_mode_of(s("juniper--k3x9"), s(bad))), Code::InvalidUsage, "{bad}");
        }
        assert_eq!(code_of(agent_mode_of(None, s(id))), Code::InvalidUsage, "for whom, with no agent?");
    }

    /// An agent reaches the platform only through its computer: `--host`,
    /// then `FRAGMENT_HOST`, then `FRAGMENT_API`, and never a default.
    #[test]
    fn an_agent_calls_its_computers_api() {
        let s = |v: &str| Some(v.to_string());
        assert_eq!(agent_host(&s("http://a"), s("http://b"), s("http://c")).unwrap(), "http://a");
        assert_eq!(agent_host(&None, s("http://b"), s("http://c")).unwrap(), "http://b");
        assert_eq!(agent_host(&None, None, s("http://api.fragment.internal")).unwrap(), "http://api.fragment.internal");
        assert_eq!(code_of(agent_host(&None, None, None)), Code::InvalidUsage);
        assert_eq!(code_of(agent_host(&None, s(" "), None)), Code::InvalidUsage);
    }

    /// A link a person opens names the platform's own origin, which a
    /// status says, never the internal host a computer's CLI calls.
    #[test]
    fn links_for_people_name_the_platform() {
        let with = |platform: &str, inbox: Option<&str>| -> FragmentStatus {
            let mut urls = json!({ "canonical": "https://g--k3x9.fragment.boats/", "platform": platform });
            if let Some(i) = inbox {
                urls["inbox"] = json!(i);
            }
            serde_json::from_value(json!({
                "name": "g--k3x9", "npub": "n", "owner": "npub1p", "role": "owner", "visibility": "link", "repo": "r",
                "pins": { "main": null, "live": null }, "counts": { "files": 0, "events": 0, "members": 1 },
                "code": { "sha": null, "operations": {}, "error": null }, "viewToken": null, "inboxToken": null,
                "urls": urls,
            }))
            .expect("a status")
        };
        let status = |platform: &str| with(platform, None);
        let agent = api::Client::new("http://api.fragment.internal", api::Signer::Agent(api::AgentMode { agent: "j--k3x9".into(), acting_for: None }));
        assert_eq!(platform_of(&agent, &status("https://fragment.club/")), "https://fragment.club");
        assert_eq!(platform_of(&agent, &status("")), "http://api.fragment.internal", "an older host names none");
        // a webhook's sender: a box's public inbox where the status names
        // one, else the platform, as before
        assert_eq!(inbox_of(&agent, &with("https://chat.example.net", Some("https://inbox.tailnet.ts.net/"))), "https://inbox.tailnet.ts.net");
        assert_eq!(inbox_of(&agent, &status("https://fragment.club/")), "https://fragment.club");
        assert_eq!(inbox_of(&agent, &status("")), "http://api.fragment.internal");
        assert_eq!(platform_of(&agent, &with("https://chat.example.net", Some("https://inbox.tailnet.ts.net"))), "https://chat.example.net", "a join link stays on the platform");
    }

    /// Goal: a deploy of a folder mints one storage token, reads main's
    /// head once (its sync's), lists once, and nudges the pins once.
    /// Method: count the fake's requests for a first deploy and for one
    /// after an edit. Before, each minted two tokens, read main's head four
    /// times, listed twice, and refreshed twice.
    #[test]
    fn a_deploy_mints_one_token_and_refreshes_once() {
        let mock = crate::mockcs::start();
        mock.seed_repo("t--k3x9", &[]);
        let c = api::Client::new(&mock.url, auth::fixed(7));
        let dir = std::env::temp_dir().join(format!("fragment-deploy-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("site")).unwrap();
        std::fs::write(dir.join("site/index.html"), "<h1>one</h1>").unwrap();
        mock.take_requests("");
        let count = |routes: &[(&str, u32)]| -> std::collections::BTreeMap<String, u32> { routes.iter().map(|(r, n)| (r.to_string(), *n)).collect() };

        let Deployed::Live { live_tip, .. } = deploy(&c, "t--k3x9", Some(&dir), None).unwrap() else { panic!("a live deploy") };
        assert_eq!((mock.branch("t--k3x9", "live"), mock.branch("t--k3x9", "main")), (Some(live_tip.clone()), Some(live_tip)), "live at main's tip");
        assert_eq!(
            mock.take_requests(""),
            count(&[("GET storage-token", 1), ("GET branch", 1), ("GET files/metadata", 1), ("POST commit-pack", 1), ("POST deploy", 1), ("POST refresh", 1)]),
            "main's head, one listing, one token, the platform's deploy, one nudge"
        );

        std::fs::write(dir.join("site/index.html"), "<h1>two</h1>").unwrap();
        let Deployed::Live { live_tip, .. } = deploy(&c, "t--k3x9", Some(&dir), Some("two")).unwrap() else { panic!("a live deploy") };
        assert_eq!(mock.file_at("t--k3x9", "live", "site/index.html").unwrap(), b"<h1>two</h1>");
        assert_eq!(Some(live_tip), mock.branch("t--k3x9", "live"));
        assert_eq!(
            mock.take_requests(""),
            count(&[("GET storage-token", 1), ("GET branch", 1), ("GET files/metadata", 1), ("POST commit-pack", 1), ("POST deploy", 1), ("POST refresh", 1)])
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Goal: a deploy of a folder whose files live holds already commits
    /// nothing and says nothing changed, naming live as it was; a deploy
    /// that changes something says it changed. Method: the fake host
    /// answers `changed` as the cell does; a deploy, the same deploy
    /// again, then one after an edit, each one's answer and the second's
    /// requests read.
    #[test]
    fn a_deploy_of_what_is_live_already_says_nothing_changed() {
        let mock = crate::mockcs::start();
        mock.seed_repo("t--k3x9", &[]);
        let c = api::Client::new(&mock.url, auth::fixed(7));
        let dir = std::env::temp_dir().join(format!("fragment-deploy-same-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("site")).unwrap();
        std::fs::write(dir.join("site/index.html"), "<h1>one</h1>").unwrap();
        let Deployed::Live { live_tip: first, changed, .. } = deploy(&c, "t--k3x9", Some(&dir), None).unwrap() else { panic!("a live deploy") };
        assert_eq!(changed, Some(true), "the first deploy makes live");
        mock.take_requests("");

        let Deployed::Live { live_tip, changed, synced } = deploy(&c, "t--k3x9", Some(&dir), None).unwrap() else { panic!("a live deploy") };
        assert_eq!((live_tip.as_str(), changed), (first.as_str(), Some(false)), "live where it was, and the answer says so");
        assert!(synced.is_some_and(|r| r.pushed.is_empty()), "the folder's sync sent nothing");
        let requests = mock.take_requests("");
        assert_eq!(requests.get("POST commit-pack"), None, "no commit: {requests:?}");
        assert_eq!(mock.branch("t--k3x9", "live"), Some(first.clone()));
        assert_eq!(nothing_changed(&live_tip), format!("Nothing changed: live is still {}, which already holds main's files.", &first[..12]));

        std::fs::write(dir.join("site/index.html"), "<h1>two</h1>").unwrap();
        let Deployed::Live { live_tip, changed, .. } = deploy(&c, "t--k3x9", Some(&dir), None).unwrap() else { panic!("a live deploy") };
        assert_eq!(changed, Some(true), "a deploy that changes something says so");
        assert_ne!(live_tip, first);
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Goal: `fragment agent` refuses what the platform would before
    /// anything is sent (the host here answers nothing), so a bad picture
    /// never leaves a rename half done: a blank name, one past 120
    /// characters, a picture file that is no image, missing, or past 256
    /// KiB (`face::check_picture`), each usage (exit 2) or an error,
    /// naming why.
    #[test]
    fn an_agents_name_and_picture_are_checked_before_anything_is_sent() {
        let c = api::Client::new("http://127.0.0.1:9", auth::fixed(7));
        for name in ["  ", &"n".repeat(fragment_proto::limits::TITLE_MAX_CHARS + 1)] {
            let err = agent_face(&c, "j--k3x9", Some(name), None, false).unwrap_err();
            assert_eq!(classify_err(&err), Code::InvalidUsage);
            assert!(err.to_string().contains("1 to 120 characters"), "{err}");
        }
        assert!(!agent_face(&c, "j--k3x9", None, None, false).unwrap(), "nothing asked, nothing sent");
        let dir = std::env::temp_dir().join(format!("fragment-agent-face-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (text, big) = (dir.join("me.txt"), dir.join("big.png"));
        std::fs::write(&text, "not a picture").unwrap();
        std::fs::write(&big, [&b"\x89PNG"[..], &vec![0u8; fragment_proto::limits::PICTURE_MAX_BYTES]].concat()).unwrap();
        for (file, said) in [(&text, "is not a picture"), (&big, "a picture is at most 262144")] {
            let err = agent_face(&c, "j--k3x9", Some("Frank"), Some(file), false).unwrap_err();
            assert_eq!(classify_err(&err), Code::InvalidUsage, "{}", file.display());
            assert!(err.to_string().contains(&file.display().to_string()) && err.to_string().contains(said), "{err}");
        }
        let err = agent_face(&c, "j--k3x9", Some("Frank"), Some(&dir.join("gone.png")), false).unwrap_err().to_string();
        assert!(err.contains("reading") && err.contains("gone.png"), "{err}");
        std::fs::remove_dir_all(&dir).ok();
    }

    fn coded(code: Code) -> anyhow::Error {
        anyhow::Error::new(CodedError { code, msg: "the answer was lost".into() })
    }

    /// Goal: a failed operation call always names its id, and one whose
    /// outcome is unknown says to call it again with that id. Method: the
    /// envelope of a call's outcome_unknown, of its refusal, and of the same
    /// outcome_unknown from a write with no id.
    #[test]
    fn a_failed_call_names_its_id() {
        let (err, code) = error_body(&coded(Code::OutcomeUnknown).context(CallId::call("cli-00000000000000ab")));
        assert_eq!((err["code"].as_str(), code.exit_status()), (Some("outcome_unknown"), 1));
        assert_eq!(err["id"], "cli-00000000000000ab");
        assert!(err["hint"].as_str().is_some_and(|h| h.contains("--id cli-00000000000000ab")), "{err}");
        assert!(err["message"].as_str().is_some_and(|m| m.starts_with("operation id cli-00000000000000ab: ")), "{err}");

        let (err, _) = error_body(&coded(Code::Forbidden).context(CallId::call("mine")));
        assert_eq!((err["code"].as_str(), err["id"].as_str()), (Some("forbidden"), Some("mine")));
        assert!(!err["hint"].as_str().unwrap_or("").contains("--id"), "a refusal is not retried by id: {err}");

        let (err, _) = error_body(&coded(Code::OutcomeUnknown));
        assert!(err.get("id").is_none() && !err["hint"].as_str().unwrap_or("").contains("--id"), "{err}");
    }

    /// Goal: a SimpleX move refused because its connector's name is taken
    /// (a move that stopped made it) says `--back`, and never hints that
    /// the fragment be removed. Invalid: any other refusal keeps its own
    /// code and hint.
    #[test]
    fn a_stopped_making_says_back_never_remove() {
        let taken = anyhow::Error::new(CodedError { code: Code::NameTaken, msg: "its connector's making: 409 already_exists: juniper-simplex--k3x9 exists".into() });
        let (err, _) = error_body(&stopped_making(taken));
        let (message, hint) = (err["message"].as_str().unwrap_or(""), err["hint"].as_str().unwrap_or(""));
        assert!(message.contains("--back archives it, then --yes"), "{err}");
        assert!(!hint.contains("fragment rm") && !message.contains("fragment rm"), "{err}");
        let (err, _) = error_body(&stopped_making(coded(Code::Conflict)));
        assert_eq!((err["code"].as_str(), err["hint"].as_str()), (Some("conflict"), Some(Code::Conflict.hint())));
    }

    /// Goal: `fragment host <url>` changes the host and keeps the config's
    /// other keys (it rewrote the file with `host` and `secret_key` only,
    /// so any other key was lost). Method: the config lives
    /// under HOME, so this test runs the command in a copy of itself with a
    /// HOME of its own, then reads the file.
    #[test]
    fn host_keeps_the_other_config_keys() {
        if std::env::var_os("FRAGMENT_TEST_RUN_HOST").is_some() {
            return run(Cli::parse_from(["fragment", "host", "http://127.0.0.1:2"])).unwrap();
        }
        let home = std::env::temp_dir().join(format!("fragment-host-config-{}", std::process::id()));
        let dir = home.join(if cfg!(target_os = "macos") { "Library/Application Support" } else { ".config" }).join("fragment");
        std::fs::create_dir_all(&dir).unwrap();
        let config = |host: &str| json!({ "host": host, "secret_key": "07".repeat(32), "note": "kept" });
        std::fs::write(dir.join("config.json"), config("http://127.0.0.1:1").to_string()).unwrap();
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "tests::host_keeps_the_other_config_keys"])
            .env("FRAGMENT_TEST_RUN_HOST", "1")
            .env("HOME", &home)
            .env_remove("XDG_CONFIG_HOME")
            .env_remove("FRAGMENT_OUTPUT")
            .output()
            .unwrap();
        let after: Value = serde_json::from_slice(&std::fs::read(dir.join("config.json")).unwrap()).unwrap();
        std::fs::remove_dir_all(&home).ok();
        assert!(child.status.success(), "{}", String::from_utf8_lossy(&child.stdout));
        assert_eq!(after, config("http://127.0.0.1:2"));
    }

    /// Goal: with nothing named, the CLI calls production's platform, and
    /// a host named once wins after: `--host`, then `FRAGMENT_HOST`, then
    /// the config's. Method: each order of them.
    #[test]
    fn the_default_host_is_finite_chat_and_a_named_one_wins() {
        let s = |v: &str| Some(v.to_string());
        let saved = Config { host: s("https://preview.finite.build"), secret_key: None };
        let none = Config { host: None, secret_key: None };
        assert_eq!(host_of(&None, None, &none), "https://finite.chat");
        assert_eq!(host_of(&None, None, &saved), "https://preview.finite.build");
        assert_eq!(host_of(&None, s("http://127.0.0.1:8790"), &saved), "http://127.0.0.1:8790");
        assert_eq!(host_of(&s("http://a"), s("http://127.0.0.1:8790"), &saved), "http://a");
    }

    /// Goal: `fragment skill` and `fragment guide` name the host they would
    /// call, and leave no blank. Method: each printed for a dev stack's host.
    #[test]
    fn the_agent_docs_name_the_cli_host() {
        let host = Some("http://127.0.0.1:8790/".to_string());
        for text in [agent_doc(SKILL, &host), agent_doc(GUIDE, &host)] {
            assert!(text.contains("fragment login --host http://127.0.0.1:8790") && text.contains(fragment_templates::ANY_FRAGMENT), "{text}");
            assert!(!text.contains(fragment_templates::PLATFORM_BLANK) && !text.contains(fragment_templates::FRAGMENT_BLANK));
        }
    }

    /// GUIDE.md's command reference: each `fragment …` entry of its block,
    /// its comment cut, as the commands it names (the first word, split on
    /// `|`) and every word of it (split on spaces and `[]<>|`).
    fn reference_entries() -> Vec<(Vec<String>, Vec<String>)> {
        let block = GUIDE.split_once("## Command reference\n\n```\n").and_then(|(_, rest)| rest.split_once("\n```")).expect("GUIDE.md has a command reference block").0;
        let mut entries = vec![];
        for line in block.lines() {
            let line = line.split_once(" # ").map_or(line, |(entry, _)| entry);
            for entry in line.split("fragment ").map(str::trim).filter(|e| !e.is_empty()) {
                let names = entry.split(' ').next().expect("an entry names a command").split('|').map(str::to_string).collect();
                let words = entry.split(|c: char| c.is_whitespace() || "[]<>|".contains(c)).filter(|w| !w.is_empty()).map(str::to_string).collect();
                entries.push((names, words));
            }
        }
        entries
    }

    /// An ask on its person's card is told as one (its link, how to wait);
    /// one answered as it was made (their org's key, FIN-1299) sends them
    /// no link and waits on nothing.
    #[test]
    fn an_ask_answered_as_it_was_made_tells_of_no_card() {
        use fragment_proto::vault::{AskState, SecretAsk};
        let at = |state| SecretAsk { id: "0123456789abcdef0123456789abcdef".into(), name: "linear".into(), state, expires_at: 1, url: "https://finite.test/vault/ask/0123456789abcdef0123456789abcdef".into() };
        let later = ask_waiting_said(&at(AskState::Waiting), true).unwrap_or_default();
        assert!(later.contains("/vault/ask/0123456789abcdef0123456789abcdef") && later.contains("fragment vault wait 0123456789abcdef0123456789abcdef"), "{later}");
        assert!(ask_waiting_said(&at(AskState::Waiting), false).is_some_and(|s| s.contains("waiting for their answer")));
        for state in [AskState::Saved, AskState::Declined, AskState::Expired] {
            assert_eq!(ask_waiting_said(&at(state), true), None, "{state:?}");
            assert_eq!(ask_waiting_said(&at(state), false), None, "{state:?}");
        }
    }

    /// Goal: a secret's value and an inbox token never come from argv,
    /// and a secret is never set without the hosts it may go to (the
    /// audit's M3). Method: the command lines clap takes and refuses.
    #[test]
    fn secrets_and_tokens_never_come_from_argv() {
        let parses = |args: &[&str]| Cli::try_parse_from(args.iter().copied()).is_ok();
        assert!(parses(&["fragment", "secret", "set", "x--k3x9", "API_KEY", "--to", "api.example.com"]));
        assert!(parses(&["fragment", "secret", "set", "x--k3x9", "API_KEY", "--to", "api.example.com", "--to", "eu.example.com"]));
        assert!(!parses(&["fragment", "secret", "set", "x--k3x9", "API_KEY"]), "a secret names its hosts");
        assert!(!parses(&["fragment", "secret", "set", "x--k3x9", "API_KEY", "sk-live-value", "--to", "api.example.com"]), "no value on argv");
        assert!(!parses(&["fragment", "secret", "set", "x--k3x9", "API_KEY", "sk-live-value"]));
        assert!(parses(&["fragment", "vault", "set", "linear", "--agent", "ada--k3x9", "--to", "api.linear.app"]));
        assert!(parses(&["fragment", "vault", "set", "nostr-ada", "--agent", "ada--k3x9", "--to", "finite.site", "--sign", "nip98"]));
        assert!(!parses(&["fragment", "vault", "set", "linear", "--to", "api.linear.app"]), "a Vault secret names its agents or apps");
        assert!(parses(&["fragment", "vault", "set", "telegram-ada", "--app", "tg--k3x9=TELEGRAM_BOT_TOKEN", "--to", "api.telegram.org", "--keep-value"]), "an app alone");
        assert!(parses(&["fragment", "vault", "set", "linear", "--agent", "ada--k3x9", "--app", "dash--k3x9=LINEAR_KEY", "--to", "api.linear.app"]));
        assert!(!parses(&["fragment", "vault", "set", "linear", "--app", "dash--k3x9", "--to", "api.linear.app"]), "an app names the key its code fills");
        assert!(!parses(&["fragment", "vault", "set", "linear", "lin_api_value", "--agent", "ada--k3x9"]), "no value on argv");
        // a value kept takes a flag of its own, and still names its agents
        assert!(parses(&["fragment", "vault", "set", "nostr-ada--k3x9", "--agent", "ada--k3x9", "--to", "finite.site", "--sign", "nip98", "--keep-value"]));
        assert!(!parses(&["fragment", "vault", "set", "nostr-ada--k3x9", "--to", "finite.site", "--sign", "nip98", "--keep-value"]), "a kept value's secret names its agents");
        assert!(!parses(&["fragment", "vault", "set", "nostr-ada--k3x9", "--agent", "ada--k3x9", "--keep-value=yes"]), "a flag, no value of its own");
        // a Vault name of its form alone goes in a URL: none chooses another route
        for bad in ["../computers/x", "%2e%2e/delete/nostr", "..%2fdelete%2fnostr", "linear/x", "Linear"] {
            assert!(!parses(&["fragment", "vault", "set", bad, "--agent", "ada--k3x9"]), "vault set {bad}");
            assert!(!parses(&["fragment", "vault", "rm", bad]), "vault rm {bad}");
        }
        assert!(parses(&["fragment", "vault", "rm", "linear"]), "a name of its form");
        // a person's secret is lent from their Vault, never moved out of it (FIN-615, PR 13)
        assert!(!parses(&["fragment", "secret", "set", "bot", "TOKEN", "--to", "api.telegram.org", "--from-vault", "telegram-bot"]), "no --from-vault");
        assert!(!parses(&["fragment", "vault", "set", "linear", "--agent", "ada--k3x9", "--header", "x-key", "--query", "key"]), "one place");
        assert!(!parses(&["fragment", "vault", "set", "linear", "--agent", "ada--k3x9", "--format", "Bearer {}"]), "a format is a header's");
        assert!(parses(&["fragment", "vault", "list"]) && parses(&["fragment", "vault", "rm", "linear"]));
        assert!(parses(&["fragment", "vault", "ask", "github", "--why", "Push code", "--to", "api.github.com"]));
        assert!(parses(&["fragment", "vault", "ask", "github", "--why", "Push code", "--to", "api.github.com", "--no-wait"]));
        assert!(parses(&["fragment", "vault", "ask", "cloudflare", "--replace", "--why", "the API refused the key you gave", "--to", "api.cloudflare.com"]));
        assert!(!parses(&["fragment", "vault", "ask", "cloudflare", "--replace=yes", "--why", "x"]), "a flag, no value of its own");
        assert!(parses(&["fragment", "vault", "wait", "0123456789abcdef0123456789abcdef"]));
        assert!(!parses(&["fragment", "vault", "wait", "not-an-id"]), "vault wait requires 32 lower-case hex");
        assert!(parses(&["fragment", "inbox", "x--k3x9", "--payload", "{}"]));
        assert!(!parses(&["fragment", "inbox", "x--k3x9", "--token", "t0ken", "--payload", "{}"]), "no inbox token on argv");
    }

    /// One credential of `guest_view`'s: `(agent, provider, kind, env,
    /// hosts, org)`.
    type Lent<'a> = (&'a str, &'a str, fragment_proto::computer::ProviderKind, &'a [&'a str], &'a [&'a str], Option<&'a str>);

    /// A computer's view as its guest reads it, its credentials written
    /// as the cell writes them (through `AgentCredential`); `org` added as
    /// FIN-1299's org Vault (#1953) names one. `partial`: made while a
    /// Vault did not answer.
    fn guest_view(creds: &[Lent], partial: bool) -> GuestView {
        use fragment_proto::computer::{AgentCredential, ProviderKind};
        let mut agents: Vec<Value> = vec![];
        for (agent, provider, kind, env, hosts, org) in creds {
            let prefix = if *kind == ProviderKind::Connection { "fcx" } else { "fck" };
            let c: AgentCredential = serde_json::from_value(json!({ "provider": provider, "kind": kind, "env": env, "placeholder": format!("{prefix}_{provider}_0a1b2c"), "hosts": hosts })).expect("a credential");
            let mut c = serde_json::to_value(c).expect("a credential");
            if let Some(org) = org {
                c["org"] = json!(org);
            }
            match agents.iter_mut().find(|a| a["fragment"] == *agent) {
                Some(a) => a["credentials"].as_array_mut().expect("a list").push(c),
                None => agents.push(json!({ "fragment": agent, "identity": "npub1x", "name": "x", "owner": "id:p", "credentials": [c] })),
            }
        }
        serde_json::from_value(json!({ "computer": "computer:0123456789abcdef01234567", "agents": agents, "partial": partial })).expect("a guest view")
    }

    /// Goal (FIN-1299): an agent can tell which keys it may use, by the
    /// exact name it asks for each by. Valid: each Vault secret bound to
    /// it, with its hosts and whose, its person's own beside its person's
    /// org's, and never a value or a stand-in; another agent's, a catalog's
    /// own key (it names a variable) and a connection are not its Vault's.
    /// Empty: it holds none, and is told how to ask. Revoked: a view read
    /// after its person removed one no longer lists it.
    #[test]
    fn an_agent_lists_the_keys_it_may_use() {
        use fragment_proto::computer::ProviderKind::{Connection, Own};
        const ME: &str = "juniper--k3x9";
        let held = [
            (ME, "linear", Own, &[][..], &["api.linear.app"][..], None),
            (ME, "mailchimp", Own, &[][..], &["us1.api.mailchimp.com", "login.mailchimp.com"][..], Some("Acme")),
            (ME, "openrouter", Own, &["OPENROUTER_API_KEY"][..], &["openrouter.ai"][..], None),
            (ME, "google", Connection, &["GOOGLE_OAUTH_ACCESS_TOKEN"][..], &["www.googleapis.com"][..], None),
            ("bea--k3x9", "github", Own, &[][..], &["api.github.com"][..], None),
        ];
        let keys = usable_keys(guest_view(&held, false), ME);
        assert_eq!(
            keys,
            [
                UsableKey { name: "linear".into(), hosts: vec!["api.linear.app".into()], org: None },
                UsableKey { name: "mailchimp".into(), hosts: vec!["us1.api.mailchimp.com".into(), "login.mailchimp.com".into()], org: Some("Acme".into()) },
            ]
        );
        let said = usable_said(&keys, false);
        assert!(said.contains("linear  api.linear.app  your person's\n"), "{said}");
        assert!(said.contains("mailchimp  us1.api.mailchimp.com login.mailchimp.com  Acme's, your person's org\n"), "{said}");
        assert!(said.contains("use one by its exact name: fragment vault ask <name>"), "{said}");
        let json = serde_json::to_string(&json!({ "secrets": keys })).expect("json");
        assert_eq!(json, r#"{"secrets":[{"hosts":["api.linear.app"],"name":"linear","org":null},{"hosts":["us1.api.mailchimp.com","login.mailchimp.com"],"name":"mailchimp","org":"Acme"}]}"#);
        assert!(!said.contains("fck_") && !json.contains("fck_"), "no stand-in: {said} {json}");

        // empty: none bound to it (another agent's is not its own)
        let none = usable_keys(guest_view(&held[2..], false), ME);
        assert!(none.is_empty(), "{none:?}");
        assert_eq!(usable_said(&none, false), "no keys yet: your person has given you none to use. Ask them for one with fragment vault ask <name> --why \"…\" --to <host>");
        // a view made while its person's Vault did not answer may be short:
        // it says so, never that they gave none
        assert_eq!(usable_said(&none, true), "none listed, and some may be missing: your person's Vault did not answer just now. Run it again in a minute");
        assert!(usable_said(&keys, true).ends_with("\nsome may be missing: your person's Vault did not answer just now. Run it again in a minute"));
        // an agent the view does not hold has none
        assert!(usable_keys(guest_view(&held, false), "rowan--k3x9").is_empty());

        // revoked: its person removed linear, and the next read lists it no more
        let after = usable_keys(guest_view(&held[1..], false), ME);
        assert_eq!(after.iter().map(|k| k.name.as_str()).collect::<Vec<_>>(), ["mailchimp"]);
    }

    /// Goal: asked by the name it holds, toward hosts it holds, an agent's
    /// ask needs no card, so `fragment vault list` then `ask` never shows
    /// its person a card that changes nothing. Invalid: a host it doesn't
    /// hold, a name it doesn't hold (a near miss: `linear-api-key` for
    /// `linear`), another agent's, a catalog's own key, or an ask to replace
    /// it goes to its person as before.
    #[test]
    fn an_ask_for_a_key_it_holds_needs_no_card() {
        use fragment_proto::computer::ProviderKind::Own;
        use fragment_proto::vault::AskSecret;
        const ME: &str = "juniper--k3x9";
        let held = [
            (ME, "linear", Own, &[][..], &["api.linear.app", "uploads.linear.app"][..], None),
            (ME, "openrouter", Own, &["OPENROUTER_API_KEY"][..], &["openrouter.ai"][..], None),
            ("bea--k3x9", "github", Own, &[][..], &["api.github.com"][..], None),
        ];
        let ask = |name: &str, hosts: &[&str], replace: bool| AskSecret { name: name.into(), why: "Post the update".into(), hosts: hosts.iter().map(|h| h.to_string()).collect(), replace };
        let holds = |who: &str, a: AskSecret| guest_view(&held, false).holds(who, &a).map(|k| (k.placeholder, k.hosts));
        let linear = Some(("fck_linear_0a1b2c".to_string(), vec!["api.linear.app".to_string(), "uploads.linear.app".to_string()]));
        assert_eq!(holds(ME, ask("linear", &["api.linear.app"], false)), linear);
        assert_eq!(holds(ME, ask("linear", &["uploads.linear.app", "api.linear.app"], false)), linear);
        assert_eq!(holds(ME, ask("linear", &[], false)), linear, "no host named: every one it holds");
        assert_eq!(holds(ME, ask("linear", &["api.linear.app", "files.linear.app"], false)), None, "a host it doesn't hold");
        assert_eq!(holds(ME, ask("linear-api-key", &["api.linear.app"], false)), None, "a near miss");
        assert_eq!(holds(ME, ask("linear", &["api.linear.app"], true)), None, "asked to be replaced");
        assert_eq!(holds(ME, ask("github", &["api.github.com"], false)), None, "another agent's");
        assert_eq!(holds(ME, ask("openrouter", &["openrouter.ai"], false)), None, "a catalog's own key");
        // a view made while a Vault did not answer may lend an org's key
        // their own shadows (FIN-1299): it is no proof, and the ask goes on
        assert!(guest_view(&held, true).holds(ME, &ask("linear", &["api.linear.app"], false)).is_none(), "a partial view");
    }

    /// Goal: a connected service is called through the `connection` noun
    /// (`fragment connection call`), as the CLI's other groups are. `api`
    /// is the platform's word (docs/api.md), and no release or image
    /// shipped an `api` subcommand, so it is cut, never kept as an alias.
    /// Method: the command lines clap takes and refuses.
    #[test]
    fn a_connected_service_is_called_through_its_connection() {
        let parses = |args: &[&str]| Cli::try_parse_from(args.iter().copied()).is_ok();
        let graphql = ["linear", "POST", "https://api.linear.app/graphql", "--query", "query { viewer { name } }"];
        assert!(parses(&[&["fragment", "connection", "call"][..], &graphql].concat()));
        assert!(parses(&["fragment", "connection", "call", "google", "GET", "https://www.googleapis.com/drive/v3/files", "--param", "pageSize=5", "--out", "f.json", "--env", "GOOGLE_OAUTH_ACCESS_TOKEN", "--timeout", "600"]));
        assert!(parses(&["fragment", "connection", "call", "github", "PATCH", "https://api.github.com/repos/o/r/issues/1", "--body", "@b.json", "--header", "Accept: application/vnd.github+json"]));
        assert!(!parses(&["fragment", "connection", "call", "linear", "POST"]), "a call names its address");
        assert!(!parses(&["fragment", "connection", "linear", "GET", "https://api.linear.app/graphql"]), "a call is named");
        assert!(!parses(&[&["fragment", "api"][..], &graphql].concat()), "no `api` subcommand");
    }

    /// Goal: a write is one file's text, or several files from a folder in
    /// one commit, never both. Method: the command lines clap takes and
    /// refuses.
    #[test]
    fn a_write_is_one_files_text_or_several_from_a_folder() {
        let parses = |args: &[&str]| Cli::try_parse_from(args.iter().copied()).is_ok();
        assert!(parses(&["fragment", "write", "x--k3x9", "a.md", "--text", "t"]));
        assert!(parses(&["fragment", "write", "x--k3x9", "a.md", "b.json", "--dir", "out"]));
        assert!(!parses(&["fragment", "write", "x--k3x9", "a.md", "--text", "t", "--dir", "out"]), "--text names no folder");
        assert!(!parses(&["fragment", "write", "x--k3x9", "a.md", "--from", "f", "--dir", "out"]), "--from names no folder");
        assert!(!parses(&["fragment", "write", "x--k3x9", "--dir", "out"]), "a write names its paths");
    }

    /// Goal: `fragment rm` deletes only what was typed back in full at a
    /// terminal's prompt, and a script says --yes or is not asked (Paul,
    /// 2026-11-17). Valid: the name, its line end or spaces aside. Invalid:
    /// nothing, a bare label, another case, another fragment's name.
    #[test]
    fn rm_deletes_only_its_name_typed_back() {
        for typed in ["garden--k3x9\n", "garden--k3x9", "  garden--k3x9 \r\n"] {
            assert!(rm_confirmed("garden--k3x9", typed), "{typed:?}");
        }
        for typed in ["", "\n", "y\n", "yes\n", "garden\n", "Garden--k3x9\n", "garden--k3x8\n", "garden--k3x9x\n"] {
            assert!(!rm_confirmed("garden--k3x9", typed), "{typed:?}");
        }
        let parses = |args: &[&str]| Cli::try_parse_from(args.iter().copied()).is_ok();
        assert!(parses(&["fragment", "rm", "garden--k3x9"]) && parses(&["fragment", "rm", "garden--k3x9", "--yes"]));
        assert!(parses(&["fragment", "archive", "garden--k3x9"]) && parses(&["fragment", "unarchive", "garden"]));
        assert!(!parses(&["fragment", "archive"]) && !parses(&["fragment", "unarchive", "a--k3x9", "b--k3x9"]), "one fragment each");
    }

    /// Goal: GUIDE.md's command reference is the CLI's, not a copy that
    /// drifts from it. Method: walk clap's tree; every command and
    /// subcommand that is not hidden has an entry in the reference that
    /// names it (its parents first, it among the entry's words), and each
    /// long flag of its own is in one of its entries (`--host`, `--json`
    /// and `-v`, global, are listed under the block). Invalid: an entry
    /// for no command.
    #[test]
    fn the_guide_lists_every_command_and_flag() {
        use clap::CommandFactory;
        let entries = reference_entries();
        let mut missing = vec![];
        let mut stack: Vec<(Vec<String>, &clap::Command)> = vec![];
        let cli = Cli::command();
        stack.extend(cli.get_subcommands().filter(|c| !c.is_hide_set()).map(|c| (vec![c.get_name().to_string()], c)));
        while let Some((path, cmd)) = stack.pop() {
            let its: Vec<&Vec<String>> = entries.iter().filter(|(names, words)| names.contains(&path[0]) && path[1..].iter().all(|p| words.contains(p))).map(|(_, words)| words).collect();
            if its.is_empty() {
                missing.push(format!("fragment {}", path.join(" ")));
            }
            for flag in cmd.get_arguments().filter(|a| !a.is_hide_set() && !a.is_global_set()).filter_map(|a| a.get_long()).map(|l| format!("--{l}")) {
                if !its.iter().any(|words| words.contains(&flag)) {
                    missing.push(format!("fragment {} {flag}", path.join(" ")));
                }
            }
            stack.extend(cmd.get_subcommands().filter(|c| !c.is_hide_set()).map(|c| ([path.clone(), vec![c.get_name().to_string()]].concat(), c)));
        }
        missing.sort();
        assert!(missing.is_empty(), "GUIDE.md's command reference lacks:\n{}", missing.join("\n"));
        let commands: Vec<&str> = cli.get_subcommands().map(|c| c.get_name()).collect();
        for (names, _) in &entries {
            assert!(names.iter().all(|n| commands.contains(&n.as_str())), "GUIDE.md's reference names {names:?}, no command");
        }
    }

    /// A platform that knows no key: it answers every request 401, as a
    /// host answers a key no one approved yet. Its origin.
    fn a_platform_that_knows_no_key() -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let base = origin.clone();
        std::thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                let (mut head, mut byte) = (Vec::new(), [0u8; 1]);
                while !head.ends_with(b"\r\n\r\n") && std::io::Read::read(&mut stream, &mut byte).unwrap_or(0) == 1 {
                    head.push(byte[0]);
                }
                // its body read, so closing never resets what it answers
                let head = String::from_utf8_lossy(&head).to_string();
                let length = head.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|n| n.trim().parse::<usize>().unwrap_or(0))).unwrap_or(0);
                let _ = std::io::Read::read_exact(&mut stream, &mut vec![0u8; length.min(1 << 16)]);
                // no one holds the key yet; it asks for a code to be typed
                let (status, body) = match head.starts_with("POST /cli/begin ") {
                    true => ("200 OK", json!({ "code": "WDJB-MJHT", "url": format!("{base}/cli"), "expiresAt": 0 }).to_string()),
                    false => ("401 Unauthorized", r#"{"error":"unauthenticated","message":"this key belongs to no one"}"#.to_string()),
                };
                let answer = format!("HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len());
                let _ = std::io::Write::write_all(&mut stream, answer.as_bytes());
            }
        });
        origin
    }

    /// Goal: `fragment login --host` is typed once: the host it named,
    /// once it answered, is the config's, so every later command (and the
    /// next `fragment login`, after a `--no-wait`) calls it. Valid: a named
    /// host that answers as a platform does (401: this key is no one's yet;
    /// its code to type, from `POST /cli/begin`)
    /// is kept, beside the key. Invalid: a named host that does not answer
    /// is not kept, nor is a FRAGMENT_HOST (the environment's to keep
    /// naming). Method: a copy of this test runs each login with a HOME of
    /// its own, against such a platform, a closed port, and another platform
    /// named by the environment.
    #[test]
    fn login_keeps_the_host_it_named() {
        if let Ok(host) = std::env::var("FRAGMENT_TEST_LOGIN_HOST") {
            let mut args = vec!["fragment", "login", "--no-wait", "--no-browser"];
            if !host.is_empty() {
                args.extend(["--host", host.as_str()]);
            }
            return run(Cli::parse_from(args)).unwrap();
        }
        let (platform, other) = (a_platform_that_knows_no_key(), a_platform_that_knows_no_key());
        let home = std::env::temp_dir().join(format!("fragment-login-host-{}", std::process::id()));
        let file = home.join(if cfg!(target_os = "macos") { "Library/Application Support" } else { ".config" }).join("fragment/config.json");
        let login = |named: &str, env: Option<&str>| {
            let mut child = std::process::Command::new(std::env::current_exe().unwrap());
            child.args(["--exact", "tests::login_keeps_the_host_it_named", "--nocapture"]).env("FRAGMENT_TEST_LOGIN_HOST", named).env("HOME", &home);
            for unset in ["XDG_CONFIG_HOME", "FRAGMENT_HOST", "FRAGMENT_AS_AGENT", "FRAGMENT_FOR", "FRAGMENT_OUTPUT"] {
                child.env_remove(unset);
            }
            if let Some(host) = env {
                child.env("FRAGMENT_HOST", host);
            }
            child.output().unwrap()
        };
        let config = || -> Value { serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap() };
        let out = login(&platform, None);
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stdout));
        let kept = config();
        assert_eq!(kept["host"], json!(platform), "the host it named is kept: {kept}");
        assert!(kept["secret_key"].as_str().is_some_and(|k| k.len() == 64), "beside its key: {kept}");
        let refused = login("http://127.0.0.1:1", None);
        let after_refused = config();
        let by_env = login("", Some(&other));
        let after_env = config();
        std::fs::remove_dir_all(&home).ok();
        assert!(!refused.status.success(), "a host that does not answer is no login");
        assert_eq!(after_refused, kept, "and is not kept");
        assert!(by_env.status.success() && String::from_utf8_lossy(&by_env.stdout).contains(&other), "{}", String::from_utf8_lossy(&by_env.stdout));
        assert_eq!(after_env, kept, "a FRAGMENT_HOST is not kept");
    }
}
