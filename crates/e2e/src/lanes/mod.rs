//! The sections, in the order they run.

mod admin;
mod agent_app;
mod agent_own;
mod agent_ask;
mod agent_restart;
mod agent_sharing;
mod agent_smoke;
mod ai_pictures;
mod ai_tools;
mod app;
mod awake;
mod appfiles;
mod blobs;
mod board;
mod brain;
mod chat;
mod chat_seed;
mod codestore;
mod author;
mod billing;
mod checkout;
mod box_connections;
mod box_engine_cut;
mod box_prices;
mod computers;
mod disks;
pub(crate) mod dns;
mod control;
mod credentials;
mod connections;
mod delegation;
mod export;
mod faces;
mod deliver;
mod doc;
mod doc_for;
mod door;
mod embed;
mod passkeys;
mod private_agent;
mod home_places;
pub(crate) use private_agent::PrivateHome;
mod finite_private;
mod personal_history;
mod search;
mod search_across;
mod search_bench;
mod import_release;
mod governance;
mod frames;
mod icons;
pub mod hermes;
mod home;
mod identities;
mod idor;
mod isolation;
pub(crate) mod jobs;
mod keys;
mod stranger;
mod studio;
mod levers;
mod ledger;
mod limits;
mod mcp_connect;
mod members;
mod members_only;
mod migrations;
mod moves;
mod native;
mod notes;
mod phone;
mod pipe_live;
mod offload;
mod orgs;
mod org_fragments;
mod seat_history;
mod plane;
mod platform_agents;
mod posts;
mod public_inbox;
mod schedules;
mod restart;
mod sessions;
mod share;
pub(crate) mod simplex_door;
mod shell;
mod signin;
mod simplex_settings;
pub(crate) mod simplex_setup;
mod simplex_move;
mod site;
mod slides;
mod sync;
mod slack;
mod telegram_settings;
mod templates;
mod trials;
mod vault;
mod wipe;

use std::panic::{self, AssertUnwindSafe};
use std::time::Instant;

use anyhow::Result;

use crate::api::Api;
use crate::Suite;

/// A lane: it asks `s.section` whether its section runs, then checks.
type Lane = fn(&mut Suite, &Api) -> Result<()>;

/// The lanes, in the order they run.
const LANES: &[Lane] = &[
    control::auth,
    control::create,
    codestore::codestore,
    chat_seed::chat_seed,
    control::lockdown,
    keys::keys,
    stranger::stranger,
    members::members,
    idor::idor,
    public_inbox::public_inbox,
    identities::identities,
    signin::signin,
    mcp_connect::mcp_connect,
    door::door,
    passkeys::passkeys,
    embed::embed,
    private_agent::private_agent,
    home_places::home_places,
    native::native,
    connections::connections,
    vault::vault,
    levers::levers,
    members::secrets,
    members::secrets_page,
    members::reach,
    delegation::delegation,
    plane::files,
    plane::deploy,
    templates::templates,
    phone::add_to_phone,
    share::share,
    faces::faces,
    agent_sharing::agent_sharing,
    isolation::isolation,
    frames::frames,
    app::ops,
    app::public,
    app::effects,
    // after the last node restart before the triggers section: the cron
    // fragment's first minute passes while the sections between run (not
    // a section: its outcome waits for triggers, which reports it)
    |s, api| {
        s.cron = Some(jobs::cron(s, api).map_err(|e| format!("{e:#}")));
        Ok(())
    },
    limits::facet_cap,
    limits::capability_cost,
    // by name: its stack builds the door's image
    simplex_door::door,
    // by name, the real platform alone (a Hermes image with this release's bridge)
    simplex_move::simplex_move,
    limits::facet_restart,
    limits::lockdown,
    site::site,
    site::watch,
    icons::icons,
    author::schemas,
    author::channels,
    author::live,
    author::routes,
    author::cli,
    author::browser,
    jobs::jobs,
    |s, api| {
        let cron = s.cron.take();
        jobs::triggers(s, api, cron)
    },
    appfiles::appfiles,
    blobs::blobs,
    sessions::sessions,
    sessions::sessions_ui,
    schedules::schedules_ui,
    home::home,
    offload::offload,
    notes::notes,
    brain::brain,
    brain::brain_release,
    doc::doc,
    doc_for::doc_for,
    slides::slides,
    board::board,
    studio::studio,
    deliver::push,
    deliver::ai,
    ledger::ledger_lane,
    ledger::transcribe_lane,
    box_prices::box_prices,
    members_only::members_only,
    finite_private::finite_private,
    orgs::orgs,
    org_fragments::org_fragments,
    seat_history::seat_history,
    billing::billing,
    governance::governance,
    billing::billing_page,
    trials::trials,
    trials::trial_seats,
    admin::admin,
    admin::admin_page,
    platform_agents::platform_agents,
    shell::shell_platform,
    computers::computers,
    computers::computer_room,
    computers::computer_damage,
    agent_own::agent_own,
    awake::awake,
    disks::disks,
    box_connections::box_connections,
    box_engine_cut::box_engine_cut,
    export::export,
    personal_history::personal_history,
    search::search,
    search_across::search_across,
    search_bench::search_bench,
    import_release::import_release,
    chat::chat,
    chat::chat_history,
    shell::shell_ui,
    wipe::wipe,
    hermes::hermes,
    agent_smoke::agent_smoke,
    agent_ask::agent_ask,
    agent_app::agent_app,
    agent_restart::agent_restart,
    pipe_live::pipe_live,
    checkout::checkout,
    sync::folder_sync,
    migrations::migrations,
    moves::moves,
    moves::move_import,
    moves::move_big,
    moves::move_ui,
    moves::move_comp,
    restart::restart,
    dns::dns,
];

/// The suite split for CI (`--shard k/n`): each shard runs on a runner of
/// its own, with its own build and node, the sections it lists in the
/// lanes' order. Every section is in exactly one shard (a test below), so
/// the shards together run what one whole run does. `hermes` and
/// `computer-dns` run only by name, and `agent-smoke`, `agent-ask`, `agent-app`, `agent-restart` and `checkout` only
/// on a preview, so their shard reports each as the whole run does: one
/// skip.
///
/// Balanced by each section's median time in ten whole runs of 2026-12-22
/// and 23: 51 minutes in all. `computers` (599 s) is a shard alone, so no
/// split runs faster than it. The sections that make or wipe a computer,
/// or use this machine's Docker (their needs and uses: needs.rs,
/// `Suite::section_using`), are the second and third shards' alone:
/// `shell-ui` (594 s) and the short ones beside it (654 s), then `chat`
/// and the rest (609 s with sections that make none). The last two hold
/// only sections that make no computer (616 and 609 s), so their nodes run
/// no container and build no image. A shard's job takes about a minute
/// more, for its node and its images.
/// Shard 4 holds `triggers` and the sections from the cron
/// fragment's deploy (after `effects`) up to it, so its first cron minute
/// passes while they run, as in a whole run.
pub const SHARDS: [&[&str]; 5] = [
    &["computers", "agent-app", "agent-ask", "agent-restart", "agent-smoke", "checkout", "hermes", "import-release", "pipe-live", "search-bench", "computer-dns"],
    &["shell-ui", "computer-damage", "agent-own", "computer-awake", "faces", "disks", "box-engine-cut"],
    &[
        "chat", "billing-page", "org-fragments", "move-ui", "restart", "admin", "sessions-ui", "billing", "wipe", "governance", "migrations", "move-import", "move",
        "agent-sharing", "templates", "admin-page", "move-comp", "shell", "deploy", "blobs", "create", "codestore", "sessions", "native", "reach", "auth", "secrets-page",
        "home", "export", "computer-room", "box-connections",
    ],
    &[
        "facet-cap", "capability-cost", "simplex-door", "simplex-move", "facet-restart", "app-lockdown", "site", "watch", "icons", "schemas", "channels", "live", "routes",
        "cli", "browser", "jobs", "triggers", "finite-private", "brain", "personal-history", "search", "frames", "isolation", "members", "effects", "door", "passkeys", "embed", "private-agent",
        "home-places",
        "trials",
        "chat-history", "transcribe", "notes", "public", "files", "ops", "delegation", "secrets", "doc-for", "lockdown", "trial-seats",
    ],
    &[
        "ledger", "chat-seed", "ai", "share", "signin", "sync", "slides", "push", "move-big", "connections", "board", "studio", "doc", "appfiles", "vault",
        "brain-release", "levers", "schedules-ui", "search-across", "identities", "orgs", "seat-history", "keys", "stranger", "offload", "idor", "add-to-phone",
        "public-inbox", "platform-agents", "box-prices", "members-only", "mcp-connect",
    ],
];

/// Whether shard `k` (from 1) of the table runs the section `name`.
pub fn shard_runs(k: u32, name: &str) -> bool {
    assert!((1..=SHARDS.len() as u32).contains(&k), "a shard parsed is one of the table's: {k}");
    SHARDS[k as usize - 1].contains(&name)
}

/// Runs every lane, each with an API of its own. A lane that returns an
/// error or panics is one FAIL, and the lanes after it still run: a red run
/// reports every failure at once.
pub fn run(s: &mut Suite) {
    for lane in LANES {
        run_one(s, *lane);
    }
}

/// Runs one lane, and prints how long its section took (what a rebalance
/// of `SHARDS` reads).
pub fn run_one(s: &mut Suite, lane: impl FnOnce(&mut Suite, &Api) -> Result<()>) {
    let api = s.api();
    let before = s.ran.len();
    let t0 = Instant::now();
    let stopped = match panic::catch_unwind(AssertUnwindSafe(|| lane(s, &api))) {
        Ok(Ok(())) => None,
        Ok(Err(e)) => Some(format!("{e:#}")),
        Err(panic) => Some(format!("it panicked: {}", panic_message(panic.as_ref()))),
    };
    // every lane asks for its section before anything else
    assert!(s.ran.len() <= before + 1, "a lane runs one section");
    if let Some(why) = stopped {
        assert!(s.ran.len() == before + 1, "a lane stops early only once its section runs: {why}");
        s.stopped_early(&why);
    }
    if s.ran.len() == before + 1 {
        println!("      ({} in {:.1?})", s.ran[before], t0.elapsed());
    }
}

fn panic_message(panic: &(dyn std::any::Any + Send)) -> &str {
    match (panic.downcast_ref::<&str>(), panic.downcast_ref::<String>()) {
        (Some(s), _) => s,
        (_, Some(s)) => s,
        _ => "(no message)",
    }
}

#[cfg(test)]
mod tests {
    //! The shard table against the lanes themselves: every section a lane
    //! asks for (a dry run's plan, which asks each lane without a node) is
    //! in exactly one shard, and each shard runs exactly its own.
    use super::*;

    /// Every section the lanes ask for, in their order.
    fn sections() -> Vec<String> {
        let args = crate::hosted::parse(&["--hosted", "--zone", "finite.place", "--branch", "p5", "--dry-run"].map(String::from)).unwrap();
        let (plan, unknown) = crate::hosted::plan(None, vec![], &args.hosted.expect("a hosted dry run"));
        assert!(unknown.is_empty());
        plan.into_iter().map(|p| p.section).collect()
    }

    #[test]
    fn every_section_is_in_exactly_one_shard() {
        let sections = sections();
        assert!(sections.len() >= 45, "the plan asks every lane: {} sections", sections.len());
        for name in &sections {
            let holders: Vec<usize> = (1..=SHARDS.len()).filter(|k| SHARDS[k - 1].contains(&name.as_str())).collect();
            assert_eq!(holders.len(), 1, "{name} is in shards {holders:?}: each section is in exactly one");
        }
        for (i, shard) in SHARDS.iter().enumerate() {
            assert!(!shard.is_empty(), "shard {} runs something", i + 1);
            for name in *shard {
                assert!(sections.iter().any(|s| s == name), "shard {} names {name}, which no lane asks for", i + 1);
            }
        }
        let listed: usize = SHARDS.iter().map(|s| s.len()).sum();
        assert_eq!(listed, sections.len(), "the table names each section once");
    }

    /// `shard_runs`, which a sharded run's selection asks, follows the
    /// table: shard k runs its own sections and no other's.
    #[test]
    fn a_shard_runs_its_own_sections_alone() {
        for name in sections() {
            let runs: Vec<u32> = (1..=SHARDS.len() as u32).filter(|k| shard_runs(*k, &name)).collect();
            assert_eq!(runs.len(), 1, "{name} runs in shards {runs:?}");
        }
        assert!(!(1..=SHARDS.len() as u32).any(|k| shard_runs(k, "nonesuch")));
    }

    /// The cron fragment is deployed (after `effects`) in the shard that
    /// runs `triggers`, and every section from there to `triggers` is in
    /// that shard: its first minute passes while they run, as in a whole run.
    #[test]
    fn the_triggers_shard_holds_the_sections_from_the_cron_deploy() {
        let sections = sections();
        let at = |name: &str| sections.iter().position(|s| s == name).unwrap_or_else(|| panic!("{name} is a section"));
        let (from, to) = (at("effects") + 1, at("triggers"));
        let shard = (1..=SHARDS.len() as u32).find(|k| shard_runs(*k, "triggers")).expect("a shard runs triggers");
        for name in &sections[from..=to] {
            assert!(shard_runs(shard, name), "{name} runs between the cron deploy and triggers, so in shard {shard}");
        }
    }
}
