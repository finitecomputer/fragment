//! `memory-eval`: Agent-agnostic end-to-end memory evaluation CLI for Fragment (FIN-1082).

mod client;
mod fixture;
mod grade;
mod noise;
mod report;

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{bail, ensure, Context, Result};
use clap::{Parser, Subcommand};
use fragment_nip98::Keys;
use sha2::{Digest, Sha256};

use crate::client::{
    seed_fixture, DispatchPostOutcome, FragmentClient, ReconcileLookup, SeedOptions, SeedState,
    TurnOutcome,
};
use crate::fixture::{EvalCase, FileOp, Fixture, PreTurnCommit, StateCheck, StateCheckOutcome};
use crate::grade::{
    check_first_section_and_order, extract_section_body, grade_case, grader_impl_fingerprint,
    has_affirmative_clause_claim, GradeResult, JudgeConfig,
};
use crate::report::{
    compare_reports, CaseRunResult, DispatchIntent, DriftMarker, EvalReport, GitVersion,
    GraderInfo, StreamHeader,
};

#[derive(Parser)]
#[command(name = "memory-eval", about = "Agent-agnostic end-to-end memory eval harness for Fragment (FIN-1082)")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Validate a fixture directory offline (Brain layout, batch limits, zero FIN-780 HEAD leakage, gold pass/fail probes).
    Validate {
        #[arg(long, default_value = "fixtures/kestrel")]
        fixture: PathBuf,
        #[arg(long, default_value_t = 1)]
        scale: u8,
        #[arg(long, default_value_t = 42)]
        noise_seed: u64,
    },
    /// Seed a local/recreatable Fragment stack with the fixture Brains, Meta-Brain, chats, and paused schedules.
    Seed {
        /// Base URL of the local Fragment node (`cargo xtask dev` listens on 8790).
        #[arg(long, default_value = "http://127.0.0.1:8790")]
        base_url: String,
        #[arg(long, default_value = "fixtures/kestrel")]
        fixture: PathBuf,
        /// Large-org distractor scale (0=smoke ~40KiB, 1=~531KiB, 2=~1.21MiB, 3=~2.28MiB).
        #[arg(long, default_value_t = 1)]
        scale: u8,
        /// Deterministic seed for generated archival noise pages.
        #[arg(long, default_value_t = 42)]
        noise_seed: u64,
        /// Where to write the reusable seed state JSON.
        #[arg(long, default_value = "work/state.json")]
        state: PathBuf,
        /// Path to Fragment repo checkout running the target stack (recorded as stack_version).
        #[arg(long)]
        stack_repo: Option<PathBuf>,
        /// Optional path to an existing owner NIP-98 secret key file (hex); omit to auto-provision on `xtask dev`.
        #[arg(long)]
        key_file: Option<PathBuf>,
        /// Optional path to a separate board-owner NIP-98 key file (required on non-WorkOS stacks like `celld`).
        #[arg(long)]
        board_key_file: Option<PathBuf>,
        /// Explicitly run in single-principal chat mode (owner signs teammate lines with `[Author]` prefix; recorded in scorecard).
        #[arg(long, default_value_t = false)]
        single_principal: bool,
        /// Optional existing agent fragment name (must pair with --agent-identity and --key-file).
        #[arg(long)]
        agent: Option<String>,
        /// Optional existing agent npub identity.
        #[arg(long)]
        agent_identity: Option<String>,
        /// Agent tier written to agent.json when provisioning (`cheap`, `medium`, `high`).
        #[arg(long, default_value = "medium", value_parser = ["cheap", "medium", "high"])]
        tier: String,
        /// Runtime written to agent.json when provisioning (e.g. hermes, claude-code, codex, pi). Omit for bridge default.
        #[arg(long)]
        runtime: Option<String>,
        /// Human label for the underlying model being evaluated (recorded in scorecard provenance).
        #[arg(long, default_value = "unspecified")]
        model: String,
        /// How to seed past chats: `live-feedback` (default, chronological real turns) or `history-import` (native `kind:"history"`).
        #[arg(long, default_value = "live-feedback", value_parser = ["live-feedback", "history-import"])]
        seed_mode: String,
        /// Optional ablation to verify case provenance (`chats`, `commit2`, `meta`, `archive`).
        #[arg(long, value_parser = ["chats", "commit2", "meta", "archive"])]
        ablate: Option<String>,
        /// Allow running against the stub computer image (for offline/contract smoke tests only).
        #[arg(long, default_value_t = false)]
        allow_stub: bool,
    },
    /// Execute eval cases against a seeded Fragment environment and stream + save a version-stamped JSON scorecard.
    Run {
        #[arg(long, default_value = "work/state.json")]
        state: PathBuf,
        #[arg(long, default_value = "fixtures/kestrel")]
        fixture: PathBuf,
        /// Output JSON scorecard path (also streams per-case progress to `<out>.jsonl`).
        #[arg(long)]
        out: PathBuf,
        /// Resume from an existing `<out>.jsonl` sidecar (verifies seed/cases/grader provenance and retries non-scored rows).
        #[arg(long, default_value_t = false)]
        resume: bool,
        /// Run only comma-separated case IDs (e.g. ans-01,stl-01).
        #[arg(long)]
        only: Option<String>,
        /// Run only cases in one bucket.
        #[arg(long)]
        bucket: Option<String>,
        /// Number of trials per case for variance measurement.
        #[arg(long, default_value_t = 1)]
        trials: usize,
        /// Optional reproducible deterministic shuffle seed for case order.
        #[arg(long)]
        order_seed: Option<u64>,
        /// Per-case timeout in seconds.
        #[arg(long, default_value_t = 300)]
        timeout_secs: u64,
        /// Optional OpenAI-compatible chat/completions URL for LLM-as-judge grading.
        #[arg(long)]
        judge_url: Option<String>,
        /// Model ID for optional LLM-as-judge grading.
        #[arg(long, default_value = "gpt-4.1-mini")]
        judge_model: String,
        /// Optional file containing the API key for --judge-url.
        #[arg(long)]
        judge_key_file: Option<PathBuf>,
    },
    /// Compare a baseline scorecard against a candidate scorecard on matched case IDs.
    Compare {
        baseline: PathBuf,
        candidate: PathBuf,
        /// Override world_hash / cases_hash / ablate / seed_mode / grader / partial-run safety checks.
        #[arg(long, default_value_t = false)]
        force: bool,
    },
    /// Re-grade an existing saved JSON scorecard offline against the current grader/fixture without re-running agents.
    Regrade {
        /// Existing scorecard JSON to re-grade.
        #[arg(long = "in")]
        input: PathBuf,
        /// Fixture directory to load cases and rubrics from.
        #[arg(long, default_value = "fixtures/kestrel")]
        fixture: PathBuf,
        /// Output path for the re-graded scorecard JSON.
        #[arg(long)]
        out: PathBuf,
        /// Override world_hash, prompt/dispatched-input mismatch, or missing remote state-check evidence
        /// (even under --force, missing state-check evidence is marked failed rather than passing prose-only).
        #[arg(long, default_value_t = false)]
        force: bool,
        /// Optional OpenAI-compatible chat/completions URL for LLM-as-judge grading.
        #[arg(long)]
        judge_url: Option<String>,
        /// Model ID for optional LLM-as-judge grading.
        #[arg(long, default_value = "gpt-4.1-mini")]
        judge_model: String,
        /// Optional file containing the API key for --judge-url.
        #[arg(long)]
        judge_key_file: Option<PathBuf>,
    },
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    match cli.cmd {
        Cmd::Validate { fixture: path, scale, noise_seed } => cmd_validate(&path, scale, noise_seed),
        Cmd::Seed {
            base_url,
            fixture: path,
            scale,
            noise_seed,
            state,
            stack_repo,
            key_file,
            board_key_file,
            single_principal,
            agent,
            agent_identity,
            tier,
            runtime,
            model,
            seed_mode,
            ablate,
            allow_stub,
        } => {
            let f = Fixture::load(&resolve_fixture(&path), scale, noise_seed)?;
            let client = FragmentClient::new(&base_url);
            let existing = match (agent.as_deref(), agent_identity.as_deref()) {
                (Some(a), Some(i)) => {
                    ensure!(key_file.is_some(), "--agent requires --key-file");
                    Some((a, i))
                }
                (None, None) => None,
                _ => bail!("--agent and --agent-identity must be passed together"),
            };
            let stack_dir = stack_repo.unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")));
            let stack_ver = GitVersion::detect(&stack_dir);
            let gen_key_dir = state
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or_else(|| Path::new("."));

            let seeded = seed_fixture(
                &client,
                &f,
                SeedOptions {
                    owner_key_file: key_file.as_deref(),
                    board_key_file: board_key_file.as_deref(),
                    single_principal,
                    generated_key_dir: gen_key_dir,
                    existing_agent: existing,
                    tier: &tier,
                    runtime: runtime.as_deref(),
                    model_label: &model,
                    seed_mode: &seed_mode,
                    ablate: ablate.as_deref(),
                    allow_stub,
                    stack_git_commit: stack_ver.git_commit,
                    stack_git_branch: stack_ver.git_branch,
                    stack_git_dirty: stack_ver.git_dirty,
                },
            )?;

            if let Some(parent) = state.parent() {
                if !parent.as_os_str().is_empty() {
                    fs::create_dir_all(parent)?;
                }
            }
            fs::write(&state, serde_json::to_string_pretty(&seeded)?)?;
            println!("\nSeed complete! State saved to {}", state.display());
            println!("  Agent     : {} ({})", seeded.agent_fragment, seeded.agent_identity);
            println!(
                "  Runtime   : configured={} (tier={}, image={})",
                seeded.configured_runtime, seeded.configured_tier, seeded.computer_image
            );
            println!(
                "  World hash: {} (scale={}, noise_seed={}, principals={})",
                &seeded.world_hash[..12],
                seeded.scale,
                seeded.noise_seed,
                seeded.principal_mode
            );
            Ok(())
        }
        Cmd::Run {
            state,
            fixture: path,
            out,
            resume,
            only,
            bucket,
            trials,
            order_seed,
            timeout_secs,
            judge_url,
            judge_model,
            judge_key_file,
        } => {
            ensure!(trials >= 1, "--trials must be >= 1");
            let seeded: SeedState = serde_json::from_str(
                &fs::read_to_string(&state).with_context(|| format!("reading {}", state.display()))?,
            )?;
            let f = Fixture::load(&resolve_fixture(&path), seeded.scale, seeded.noise_seed)?;
            ensure!(
                seeded.world_hash == f.world_hash,
                "world_hash mismatch (seeded {} vs current {}); re-seed before running",
                &seeded.world_hash[..12],
                &f.world_hash[..12]
            );

            let owner_hex = fs::read_to_string(&seeded.owner_key_file)
                .with_context(|| format!("reading owner key file {}", seeded.owner_key_file))?;
            let keys = Keys::from_secret_hex(owner_hex.trim()).context("invalid NIP-98 key in owner_key_file")?;
            let client = FragmentClient::new(&seeded.base_url);

            if let Some(ref cid) = seeded.computer_id {
                if let Some(home) = seeded.chats.get("home-chat").or_else(|| seeded.chats.values().next()) {
                    client.wake_and_wait_ready(&keys, cid, home, &seeded.agent_identity, Duration::from_secs(240))?;
                }
            }

            let only_set: Option<Vec<String>> = only.map(|s| {
                s.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect()
            });
            let partial = only_set.is_some() || bucket.is_some();
            if let Some(ref ids) = only_set {
                let valid: BTreeSet<&str> = f.cases.iter().map(|c| c.id.as_str()).collect();
                for id in ids {
                    ensure!(valid.contains(id.as_str()), "unknown case id in --only: '{id}'");
                }
            }
            let selected: Vec<&EvalCase> = f
                .cases
                .iter()
                .filter(|c| bucket.as_ref().is_none_or(|b| c.bucket == *b))
                .filter(|c| only_set.as_ref().is_none_or(|ids| ids.contains(&c.id)))
                .collect();
            ensure!(!selected.is_empty(), "case filter matched 0 cases");
            let selected_ids: BTreeSet<&str> = selected.iter().map(|c| c.id.as_str()).collect();

            validate_selected_prerequisites(&f.cases, &selected_ids)?;
            let has_stateful_selection = selected.iter().any(|c| {
                c.sequence.is_some() || !c.allowed_writes.is_empty() || !c.pre_turn_commits.is_empty()
            });
            ensure!(
                trials <= 1 || !has_stateful_selection,
                "--trials > 1 is not supported for stateful/sequenced eval cases on a single seeded world \
                 (trial 2 would inherit trial 1's remote Brain mutations and live agent memory); \
                 run separate `seed` + `run --trials 1` invocations instead"
            );

            let selected = plan_case_order(selected, order_seed);

            let judge = match judge_url {
                Some(url) => {
                    let api_key = match judge_key_file {
                        Some(p) => fs::read_to_string(&p)?.trim().to_string(),
                        None => String::new(),
                    };
                    Some(JudgeConfig { url, model: judge_model.clone(), api_key })
                }
                None => None,
            };
            let grader_info = GraderInfo {
                mode: if judge.is_some() { "deterministic+judge".into() } else { "deterministic".into() },
                impl_fingerprint: Some(grader_impl_fingerprint()),
                judge_url: judge.as_ref().map(|j| j.url.clone()),
                judge_model: judge.as_ref().map(|j| j.model.clone()),
            };

            let stream_path = out.with_extension("jsonl");
            let report = run_eval_cases(
                &client,
                &keys,
                &seeded,
                &f,
                &selected,
                &stream_path,
                resume,
                trials,
                order_seed,
                partial,
                Duration::from_secs(timeout_secs),
                judge.as_ref(),
                grader_info,
            )?;
            report.print_summary();

            if let Some(parent) = out.parent() {
                if !parent.as_os_str().is_empty() {
                    fs::create_dir_all(parent)?;
                }
            }
            fs::write(&out, serde_json::to_string_pretty(&report)?)?;
            println!("\nSaved version-stamped report to {}", out.display());
            Ok(())
        }
        Cmd::Compare { baseline, candidate, force } => {
            let base: EvalReport = serde_json::from_str(
                &fs::read_to_string(&baseline).with_context(|| format!("reading {}", baseline.display()))?,
            )?;
            let cand: EvalReport = serde_json::from_str(
                &fs::read_to_string(&candidate).with_context(|| format!("reading {}", candidate.display()))?,
            )?;
            compare_reports(&base, &cand, force)
        }
        Cmd::Regrade {
            input,
            fixture: fixture_path,
            out,
            force,
            judge_url,
            judge_model,
            judge_key_file,
        } => {
            let saved: EvalReport = serde_json::from_str(
                &fs::read_to_string(&input).with_context(|| format!("reading {}", input.display()))?,
            )?;
            let f = Fixture::load(&resolve_fixture(&fixture_path), saved.scale, saved.noise_seed)?;
            if !force && saved.world_hash != f.world_hash {
                bail!(
                    "world_hash mismatch between saved report ({}) and fixture ({}); pass --force to override",
                    saved.world_hash,
                    f.world_hash
                );
            }
            let judge = match judge_url {
                Some(url) => {
                    let api_key = match judge_key_file {
                        Some(p) => fs::read_to_string(&p)?.trim().to_string(),
                        None => String::new(),
                    };
                    Some(JudgeConfig { url, model: judge_model, api_key })
                }
                None => None,
            };
            let updated = regrade_report(&saved, &f, judge.as_ref(), force)?;
            updated.print_summary();
            if let Some(parent) = out.parent() {
                if !parent.as_os_str().is_empty() {
                    fs::create_dir_all(parent)?;
                }
            }
            fs::write(&out, serde_json::to_string_pretty(&updated)?)?;
            println!("\nSaved re-graded report to {}", out.display());
            Ok(())
        }
    }
}

fn apply_state_checks_to_grade(grade: &mut GradeResult, outcomes: &[StateCheckOutcome]) {
    for sc in outcomes {
        if !sc.passed {
            grade.passed = false;
            grade.deterministic_passed = false;
            let detail = sc.detail.as_deref().unwrap_or("failed");
            grade.reasons.push(format!("state_check[{}]: {detail}", sc.label));
        }
    }
}

fn validate_selected_prerequisites(all_cases: &[EvalCase], selected_ids: &BTreeSet<&str>) -> Result<()> {
    let mut seq_steps: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for c in all_cases {
        if let Some(ref seq) = c.sequence {
            seq_steps.entry(seq.as_str()).or_default().push(c.id.as_str());
        }
    }
    for c in all_cases {
        if !selected_ids.contains(c.id.as_str()) || !c.depends_on_prev {
            continue;
        }
        let seq = c.sequence.as_deref().context("depends_on_prev case missing sequence")?;
        let steps = &seq_steps[seq];
        let pos = steps
            .iter()
            .position(|id| *id == c.id.as_str())
            .context("case not found in its own sequence")?;
        ensure!(pos > 0, "case '{}' sets depends_on_prev=true as first step of '{seq}'", c.id);
        let pred = steps[pos - 1];
        ensure!(
            selected_ids.contains(pred),
            "selected case '{}' has depends_on_prev=true, but its immediate predecessor '{}' in sequence '{seq}' is not selected; include the prerequisite step(s)",
            c.id,
            pred
        );
    }
    Ok(())
}

fn expected_dispatched_text(case: &EvalCase) -> &str {
    if case.trigger == "routine" {
        case.routine_text.as_deref().unwrap_or(&case.prompt)
    } else {
        &case.prompt
    }
}

fn hash_pre_turn_commits(commits: &[PreTurnCommit]) -> Option<String> {
    if commits.is_empty() {
        return None;
    }
    let bytes = serde_json::to_vec(commits).ok()?;
    let mut h = Sha256::new();
    h.update(&bytes);
    Some(hex::encode(h.finalize()))
}

fn state_check_head_brains(case: &EvalCase) -> Vec<&str> {
    let mut out = Vec::new();
    for sc in &case.state_checks {
        let b = match sc {
            StateCheck::BrainHeadChanged { brain }
            | StateCheck::BrainHeadUnchanged { brain }
            | StateCheck::ClaimRequiresHeadChange { brain, .. }
            | StateCheck::WaitBrainIndexed { brain, .. } => brain.as_str(),
            _ => continue,
        };
        if !out.contains(&b) {
            out.push(b);
        }
    }
    out
}

fn state_check_all_brains(case: &EvalCase) -> BTreeSet<&str> {
    let mut out = BTreeSet::new();
    for sc in &case.state_checks {
        match sc {
            StateCheck::BrainHeadChanged { brain }
            | StateCheck::BrainHeadUnchanged { brain }
            | StateCheck::BrainFileContains { brain, .. }
            | StateCheck::BrainFileForbids { brain, .. }
            | StateCheck::BrainFileOrder { brain, .. }
            | StateCheck::BrainSectionContains { brain, .. }
            | StateCheck::BrainFirstSection { brain, .. }
            | StateCheck::ClaimRequiresHeadChange { brain, .. }
            | StateCheck::WaitBrainIndexed { brain, .. } => {
                out.insert(brain.as_str());
            }
            StateCheck::MetaIncorporatedCurrent { meta_brain, child_brain } => {
                out.insert(meta_brain.as_str());
                out.insert(child_brain.as_str());
            }
        }
    }
    out
}

fn retried_case_sees_later_mutations(
    selected: &[&EvalCase],
    mutating_keys: &BTreeSet<(String, usize)>,
    dispatched_keys: &BTreeSet<(String, usize)>,
    trial: usize,
    idx: usize,
    check_self_mutated: bool,
) -> bool {
    let case = selected[idx];
    for (other_id, other_trial) in mutating_keys {
        if *other_trial > trial {
            return true;
        }
        // Only treat a case's OWN prior mutation as self-drift if that prior attempt actually
        // dispatched a turn to the agent (not when a harness `pre_turn_commit` succeeded before
        // a recoverable pre-dispatch observation error).
        if check_self_mutated
            && *other_trial == trial
            && *other_id == case.id
            && dispatched_keys.contains(&(case.id.clone(), trial))
        {
            return true;
        }
    }
    for later in &selected[idx + 1..] {
        let lk = (later.id.clone(), trial);
        if mutating_keys.contains(&lk) {
            return true;
        }
        if dispatched_keys.contains(&lk) {
            if case.sequence.is_some() && later.sequence == case.sequence {
                return true;
            }
            if case.chat != "fresh" && later.chat == case.chat {
                return true;
            }
        }
    }
    if case.chat != "fresh" {
        for (other_id, other_trial) in dispatched_keys {
            if *other_trial > trial
                && selected.iter().any(|c| c.id == *other_id && c.chat == case.chat)
            {
                return true;
            }
        }
    }
    false
}

fn make_infra_error_result(case: &EvalCase, trial: usize, err: String, drifted: bool) -> CaseRunResult {
    CaseRunResult {
        id: case.id.clone(),
        trial,
        bucket: case.bucket.clone(),
        tracks: case.tracks.clone(),
        chat: case.chat.clone(),
        trigger: case.trigger.clone(),
        prompt: case.prompt.clone(),
        answer: String::new(),
        visible_reply_count: 0,
        status: "infra_error".into(),
        grade: GradeResult {
            passed: false,
            deterministic_passed: false,
            provisional: false,
            reasons: vec![],
            judge_passed: None,
            judge_reason: None,
            judge_error: None,
        },
        tool_steps: 0,
        tools: vec![],
        tool_trace: vec![],
        state_checks: vec![],
        wall_latency_ms: 0,
        turn_latency_ms: None,
        cost_micros: None,
        agent_cost_micros: None,
        outcome: "error".into(),
        infra_error: Some(err),
        world_drifted_at_turn: drifted,
        dispatched_text: Some(expected_dispatched_text(case).to_string()),
        pre_turn_commits_hash: hash_pre_turn_commits(&case.pre_turn_commits),
        pre_turn_pins: BTreeMap::new(),
        pre_turn_writes: BTreeMap::new(),
        observed_post_turn_pins: BTreeMap::new(),
        state_check_pending: false,
        terminal: false,
        pre_block_status: None,
        pre_block_reasons: None,
        is_regrade_update: false,
        dispatched: false,
        post_turn_pins: BTreeMap::new(),
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    hex::encode(h.finalize())
}

fn is_indexable_brain_path(path: &str) -> bool {
    let lower = path.to_lowercase();
    if !(lower.ends_with(".md") || lower.ends_with(".markdown")) {
        return false;
    }
    if lower == "fragment.json"
        || lower == "app.mjs"
        || lower.starts_with("site/")
        || lower.starts_with("applib/")
        || lower.starts_with('.')
        || lower.contains("/.")
        || lower.contains(".conflict-")
    {
        return false;
    }
    let file_name = lower.rsplit('/').next().unwrap_or(&lower);
    file_name != "agents.md" && file_name != "_index.md"
}

fn state_check_indexable_paths_for_brain<'a>(case: &'a EvalCase, target_brain: &str) -> Vec<&'a str> {
    let mut out = Vec::new();
    for sc in &case.state_checks {
        let maybe_path = match sc {
            StateCheck::BrainFileContains { brain, path, .. }
            | StateCheck::BrainFileForbids { brain, path, .. }
            | StateCheck::BrainFileOrder { brain, path, .. }
            | StateCheck::BrainSectionContains { brain, path, .. }
            | StateCheck::BrainFirstSection { brain, path, .. }
                if brain == target_brain =>
            {
                Some(path.as_str())
            }
            StateCheck::WaitBrainIndexed { brain, probe: Some(p) } if brain == target_brain => {
                Some(p.path.as_str())
            }
            _ => None,
        };
        if let Some(p) = maybe_path {
            if is_indexable_brain_path(p) && !out.contains(&p) {
                out.push(p);
            }
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn run_eval_cases(
    client: &FragmentClient,
    keys: &Keys,
    seeded: &SeedState,
    f: &Fixture,
    selected: &[&EvalCase],
    stream_path: &Path,
    resume: bool,
    trials: usize,
    order_seed: Option<u64>,
    partial: bool,
    timeout: Duration,
    judge: Option<&JudgeConfig>,
    grader_info: GraderInfo,
) -> Result<EvalReport> {
    if let Some(parent) = stream_path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }

    let selected_ids: BTreeSet<&str> = selected.iter().map(|c| c.id.as_str()).collect();
    let selected_case_order: Vec<String> = selected.iter().map(|c| c.id.clone()).collect();
    let expected_header = StreamHeader {
        kind: "header".into(),
        run_id: None,
        seed_id: seeded.seed_id.clone(),
        world_hash: seeded.world_hash.clone(),
        cases_hash: f.cases_hash.clone(),
        grader: grader_info.clone(),
        order_seed,
        trials,
        selected_cases: selected_case_order,
    };
    let loaded = if resume && stream_path.exists() {
        let l = load_and_repair_sidecar(stream_path, &expected_header, &selected_ids, trials)?;
        println!(
            "Resumed {} verified completed rows ({} pending dispatches, run_id={}) from {}",
            l.prior_by_key.len(),
            l.pending_dispatches.len(),
            l.run_id,
            stream_path.display()
        );
        l
    } else {
        let run_id = generate_run_id();
        let mut new_header = expected_header;
        new_header.run_id = Some(run_id.clone());
        write_stream_header(stream_path, &new_header)?;
        LoadedSidecar { run_id, ..LoadedSidecar::default() }
    };
    let run_id = loaded.run_id;
    let mut prior_by_key = loaded.prior_by_key;
    let mut pending_state_checks = loaded.pending_state_checks;
    let mut pending_dispatches = loaded.pending_dispatches;
    let mut dispatch_attempts = loaded.dispatch_attempts;
    let prior_world_drifted = loaded.prior_world_drifted;
    let mut observed_order = loaded.observed_order;
    let mut dispatched_keys = loaded.dispatched_keys;
    let mut mutating_keys = loaded.mutating_keys;

    // If a judge is configured, retry grading any resumed rows that fell back due to a transient judge error
    // (re-grading the stored answer without re-running the agent turn, preserving recorded state-check failures!).
    if let Some(judge_cfg) = judge {
        let case_by_id: BTreeMap<&str, &EvalCase> =
            selected.iter().map(|c| (c.id.as_str(), *c)).collect();
        let retry_keys: Vec<(String, usize)> = prior_by_key
            .iter()
            .filter(|(_, r)| r.status == "scored" && r.grade.judge_error.is_some())
            .map(|(k, _)| k.clone())
            .collect();
        for key in retry_keys {
            if let (Some(case), Some(mut rec)) = (case_by_id.get(key.0.as_str()), prior_by_key.get(&key).cloned()) {
                let mut new_grade = grade_case(case, &rec.answer, rec.visible_reply_count, Some(judge_cfg))?;
                if new_grade.judge_error.is_none() {
                    apply_state_checks_to_grade(&mut new_grade, &rec.state_checks);
                    println!("  Re-graded {} (t{}) with restored judge -> {}", rec.id, rec.trial, if new_grade.passed { "PASS" } else { "FAIL" });
                    rec.grade = new_grade;
                    rec.is_regrade_update = true;
                    rec.post_turn_pins.clear();
                    append_jsonl(stream_path, &rec)?;
                    prior_by_key.insert(key, rec);
                }
            }
        }
    }

    let mut expected_pins = expected_accessible_pins(seeded);
    // Replay authorized post-turn pin transitions from EVERY valid in-scope sidecar row in file order
    // (including retriable `infra_error`/`timeout` rows and pending `DispatchIntent` pre-turn commits).
    for (brain, sha) in &loaded.replayed_pins {
        expected_pins.insert(brain.clone(), sha.clone());
    }
    // Exclude authorized `allowed_writes` of any pending pre-dispatch intent from startup drift
    // detection: if the runner crashed AFTER the server accepted a mutating turn and its edit
    // already landed, reconciling that turn below will advance `expected_pins` cleanly.
    let mut pending_allowed: BTreeSet<&str> = BTreeSet::new();
    for (cid, _) in pending_dispatches.keys() {
        if let Some(c) = selected.iter().find(|c| c.id == *cid) {
            for wb in &c.allowed_writes {
                pending_allowed.insert(wb.as_str());
            }
        }
    }
    let pins_before = read_accessible_pins(client, keys, seeded);
    let mut drift_marker_written = prior_world_drifted;
    if pins_drifted_excluding_allowed(&expected_pins, &pins_before, &pending_allowed) && !drift_marker_written {
        append_drift_marker(stream_path)?;
        drift_marker_written = true;
    }
    let run_tag = now_epoch_s();

    for trial in 1..=trials {
        // Track whether the immediately preceding step in each sequence passed (not sticky across
        // independent `depends_on_prev: false` steps that later run and succeed).
        let mut seq_prev_passed: BTreeMap<String, bool> = BTreeMap::new();
        for (case_idx, case) in selected.iter().enumerate() {
            let key = (case.id.clone(), trial);

            // Enforce dependency gating BEFORE reusing a cached dependent row, so if a resumed
            // judge retry flips a prerequisite from PASS -> FAIL, dependent rows become BLOCKED!
            if let Some(ref seq) = case.sequence {
                if case.depends_on_prev && seq_prev_passed.get(seq).copied() != Some(true) {
                    let rec = make_blocked_result(case, trial, &format!("preceding step in sequence '{seq}' did not pass"));
                    println!("Blocking {:<7} (t{trial}) [{:<10}] ... BLOCKED ({seq})", case.id, case.bucket);
                    seq_prev_passed.insert(seq.clone(), false);
                    append_jsonl(stream_path, &rec)?;
                    prior_by_key.insert(key, rec);
                    continue;
                }
            }

            if let Some(existing) = prior_by_key.get(&key) {
                if let Some(ref seq) = case.sequence {
                    seq_prev_passed.insert(
                        seq.clone(),
                        existing.status == "scored" && existing.grade.passed,
                    );
                }
                continue;
            }

            // If a previous attempt completed the agent turn cleanly and only remote state observation
            // failed transiently (`state_check_pending`), re-evaluate state checks against the preserved
            // `pre_turn_pins` and saved answer WITHOUT re-dispatching the agent — ONLY if EVERY
            // referenced accessible Brain has a recorded `observed_post_turn_pins` entry matching
            // current remote HEAD and no later mutations invalidated the observed post-turn world!
            if let Some(pending) = pending_state_checks.remove(&key) {
                print!("Resuming state checks {:<7} (t{trial}) [{:<10}] ... ", case.id, case.bucket);
                let current_pins = read_accessible_pins(client, keys, seeded);
                let ref_brains = state_check_all_brains(case);
                let later_mutated = retried_case_sees_later_mutations(
                    selected,
                    &mutating_keys,
                    &dispatched_keys,
                    trial,
                    case_idx,
                    false,
                );
                let missing_observed_pin = ref_brains.iter().any(|b| {
                    seeded.brains.contains_key(*b)
                        && !b.contains("restricted")
                        && !pending.observed_post_turn_pins.contains_key(*b)
                });
                let pin_moved = ref_brains.iter().any(|b| {
                    if !seeded.brains.contains_key(*b) || b.contains("restricted") {
                        return false;
                    }
                    match (pending.observed_post_turn_pins.get(*b), current_pins.get(*b)) {
                        (Some(obs), Some(cur)) => obs != cur,
                        _ => false,
                    }
                });
                let missing_cur_pin = ref_brains.iter().any(|b| {
                    seeded.brains.contains_key(*b)
                        && !b.contains("restricted")
                        && !current_pins.contains_key(*b)
                });
                let rec = if later_mutated || pin_moved || missing_observed_pin {
                    let unexplained_drift = pins_have_observed_mismatch(&expected_pins, &current_pins)
                        || (pin_moved && !later_mutated);
                    if unexplained_drift && !drift_marker_written {
                        append_drift_marker(stream_path)?;
                        drift_marker_written = true;
                    }
                    let mut invalidated = pending;
                    invalidated.status = "infra_error".into();
                    invalidated.state_check_pending = false;
                    invalidated.terminal = true;
                    invalidated.world_drifted_at_turn =
                        invalidated.world_drifted_at_turn || unexplained_drift;
                    invalidated.is_regrade_update = true;
                    invalidated.post_turn_pins.clear();
                    invalidated.infra_error = Some(if missing_observed_pin {
                        "cannot resolve pending state_checks: missing recorded post-turn HEAD pin evidence".into()
                    } else {
                        "cannot resolve pending state_checks: remote Brain state moved or later mutations already occurred".into()
                    });
                    invalidated
                } else if missing_cur_pin {
                    let mut still_pending = pending;
                    still_pending.is_regrade_update = true;
                    still_pending.post_turn_pins.clear();
                    still_pending.infra_error = Some(
                        "state_check observation failed: could not read current Brain HEAD pins on resume".into(),
                    );
                    still_pending
                } else {
                    let resumed_res: Result<CaseRunResult> = (|| {
                        let mut g = grade_case(case, &pending.answer, pending.visible_reply_count, judge)?;
                        let sc = evaluate_state_checks(
                            client,
                            keys,
                            seeded,
                            f,
                            case,
                            &pending.answer,
                            &pending.pre_turn_pins,
                            &pending.pre_turn_writes,
                        )?;
                        apply_state_checks_to_grade(&mut g, &sc);
                        let mut finished = pending.clone();
                        finished.status = "scored".into();
                        finished.grade = g;
                        finished.state_checks = sc;
                        finished.infra_error = None;
                        finished.state_check_pending = false;
                        finished.terminal = false;
                        finished.is_regrade_update = true;
                        finished.post_turn_pins.clear();
                        finished.pre_turn_pins.clear();
                        finished.pre_turn_writes.clear();
                        finished.observed_post_turn_pins.clear();
                        Ok(finished)
                    })();
                    match resumed_res {
                        Ok(r) => {
                            let post_eval_pins = read_accessible_pins(client, keys, seeded);
                            let missing_post_pin = ref_brains.iter().any(|b| {
                                seeded.brains.contains_key(*b)
                                    && !b.contains("restricted")
                                    && (!pending.observed_post_turn_pins.contains_key(*b)
                                        || !post_eval_pins.contains_key(*b))
                            });
                            let raced_moved = ref_brains.iter().any(|b| {
                                if !seeded.brains.contains_key(*b) || b.contains("restricted") {
                                    return false;
                                }
                                matches!(
                                    (pending.observed_post_turn_pins.get(*b), post_eval_pins.get(*b)),
                                    (Some(obs), Some(cur)) if obs != cur
                                )
                            });
                            if raced_moved {
                                let unexplained_drift = pins_have_observed_mismatch(&expected_pins, &post_eval_pins)
                                    || ref_brains.iter().any(|b| {
                                        pending.observed_post_turn_pins.get(*b).is_some_and(|obs| {
                                            post_eval_pins.get(*b).is_some_and(|cur| cur != obs)
                                        })
                                    });
                                if unexplained_drift && !drift_marker_written {
                                    append_drift_marker(stream_path)?;
                                    drift_marker_written = true;
                                }
                                let mut invalidated = pending;
                                invalidated.status = "infra_error".into();
                                invalidated.state_check_pending = false;
                                invalidated.terminal = true;
                                invalidated.world_drifted_at_turn =
                                    invalidated.world_drifted_at_turn || unexplained_drift;
                                invalidated.is_regrade_update = true;
                                invalidated.post_turn_pins.clear();
                                invalidated.infra_error = Some(
                                    "cannot resolve pending state_checks: remote Brain HEAD moved during state observation".into(),
                                );
                                invalidated
                            } else if missing_post_pin {
                                let mut still_pending = pending;
                                still_pending.is_regrade_update = true;
                                still_pending.post_turn_pins.clear();
                                still_pending.infra_error = Some(
                                    "state_check post-verification failed: missing remote Brain HEAD observation (retry with --resume)".into(),
                                );
                                still_pending
                            } else {
                                for wb in &case.allowed_writes {
                                    if let Some(cur_sha) = post_eval_pins.get(wb) {
                                        expected_pins.insert(wb.clone(), cur_sha.clone());
                                    }
                                }
                                r
                            }
                        }
                        Err(e) => {
                            let mut still_pending = pending;
                            still_pending.is_regrade_update = true;
                            still_pending.post_turn_pins.clear();
                            still_pending.infra_error = Some(format!("state_check observation failed: {e:#}"));
                            still_pending
                        }
                    }
                };
                if let Some(ref seq) = case.sequence {
                    seq_prev_passed.insert(seq.clone(), rec.status == "scored" && rec.grade.passed);
                }
                println!(
                    "{} (resumed state check)",
                    if rec.status != "scored" {
                        rec.status.to_uppercase()
                    } else if rec.grade.passed {
                        "PASS".to_string()
                    } else {
                        "FAIL".to_string()
                    }
                );
                append_jsonl(stream_path, &rec)?;
                prior_by_key.insert(key, rec);
                continue;
            }

            // If a previous run persisted a pre-dispatch `DispatchIntent` and crashed before
            // checkpointing its `CaseRunResult`, reconcile that EXACT target chat + stable `msg_id`
            // against the live server BEFORE ever sending another request!
            if let Some(intent) = pending_dispatches.remove(&key) {
                print!("Reconciling {:<7} (t{trial}) [{:<10}] ... ", case.id, case.bucket);
                let later_mutated = retried_case_sees_later_mutations(
                    selected,
                    &mutating_keys,
                    &dispatched_keys,
                    trial,
                    case_idx,
                    false,
                );
                let intent_matches = intent.trigger == case.trigger
                    && intent.dispatched_text == expected_dispatched_text(case);
                let mut turn_pin_updates = intent.pre_turn_commit_pins.clone();
                let mut from_reconciled_accepted = false;
                let res = if later_mutated || !intent_matches {
                    let why = if !intent_matches {
                        format!(
                            "pending dispatch intent '{}' does not match current case trigger/text",
                            intent.msg_id
                        )
                    } else {
                        "cannot reconcile pending dispatch intent: later mutations already occurred".into()
                    };
                    Ok(make_unknown_dispatch_result(case, trial, why))
                } else {
                    match client.reconcile_dispatched_turn(keys, &seeded.owner_id, &intent) {
                        ReconcileLookup::Accepted { seq } => {
                            from_reconciled_accepted = true;
                            let turn = client.wait_for_turn_outcome(
                                keys,
                                keys,
                                &intent.target_chat,
                                &seeded.agent_fragment,
                                &seeded.agent_identity,
                                &intent.target_fragment,
                                &intent.target_channel,
                                seq,
                                intent.work_cursor_start,
                                intent.chat_cursor_start,
                                intent.ledger_before,
                                Instant::now(),
                                timeout,
                            );
                            score_turn_outcome(
                                client,
                                keys,
                                seeded,
                                f,
                                case,
                                trial,
                                turn,
                                judge,
                                &intent.pre_turn_pins,
                                &intent.pre_turn_writes,
                            )
                        }
                        ReconcileLookup::NotAccepted => {
                            let cur_pins = read_accessible_pins(client, keys, seeded);
                            let allowed_already_moved = case.allowed_writes.iter().any(|wb| {
                                matches!(
                                    (intent.pre_turn_pins.get(wb), cur_pins.get(wb)),
                                    (Some(b), Some(a)) if b != a
                                )
                            });
                            if allowed_already_moved {
                                Ok(make_unknown_dispatch_result(
                                    case,
                                    trial,
                                    format!(
                                        "pending dispatch '{}' not found on {}/{}, yet an authorized Brain HEAD already moved",
                                        intent.msg_id, intent.target_fragment, intent.target_channel
                                    ),
                                ))
                            } else {
                                // Server positively does not hold `intent.msg_id`: reuse the persisted
                                // `target_chat` and EXACT same `intent.msg_id` so even a racing network
                                // delivery deduplicates idempotently on the server.
                                execute_dispatch_post_and_wait(
                                    client,
                                    keys,
                                    seeded,
                                    f,
                                    case,
                                    trial,
                                    &intent,
                                    timeout,
                                    judge,
                                )
                            }
                        }
                        ReconcileLookup::Unknown(reason) => {
                            Ok(make_unknown_dispatch_result(case, trial, reason))
                        }
                    }
                };
                let rec = finalize_dispatched_case(
                    client,
                    keys,
                    seeded,
                    case,
                    trial,
                    res,
                    &intent.pre_turn_pins,
                    intent.pre_pin_mismatch,
                    intent.retried_after_later_mutation || later_mutated,
                    from_reconciled_accepted,
                    &mut turn_pin_updates,
                    &mut expected_pins,
                    &mut drift_marker_written,
                    stream_path,
                )?;
                if !rec.post_turn_pins.is_empty() {
                    mutating_keys.insert(key.clone());
                }
                if rec.dispatched {
                    dispatched_keys.insert(key.clone());
                    observed_order.push(format!("{}#t{trial}", rec.id));
                }
                if let Some(ref seq) = case.sequence {
                    seq_prev_passed.insert(seq.clone(), rec.status == "scored" && rec.grade.passed);
                }
                print_case_outcome(&rec);
                append_jsonl(stream_path, &rec)?;
                prior_by_key.insert(key, rec);
                continue;
            }

            // In `history-import` mode, `kind:"history"` only loads on first turn in THAT chat,
            // so fresh-chat cases needing live cross-chat memory are explicitly `not_applicable`.
            // By contrast, `--ablate chats` STILL RUNS these cases so we empirically verify no provenance leak!
            if seeded.seed_mode == "history-import"
                && seeded.ablate.as_deref() != Some("chats")
                && case.requires_live_memory
                && case.chat == "fresh"
            {
                let rec = make_na_result(case, trial, "history-import mode does not deliver unvisited chat history into fresh chats");
                if let Some(ref seq) = case.sequence {
                    seq_prev_passed.insert(seq.clone(), false);
                }
                append_jsonl(stream_path, &rec)?;
                prior_by_key.insert(key, rec);
                continue;
            }

            // Detect mid-run resume retrying an earlier case AFTER later cases already mutated
            // remote Brain state or advanced the same sequence / shared chat (or after a prior
            // failed attempt of this same case already mutated remote state)!
            let retried_after_later_mutation = retried_case_sees_later_mutations(
                selected,
                &mutating_keys,
                &dispatched_keys,
                trial,
                case_idx,
                true,
            );
            if retried_after_later_mutation && !drift_marker_written {
                append_drift_marker(stream_path)?;
                drift_marker_written = true;
            }

            // Apply any deterministic harness-driven pre-turn Brain commits (e.g. inventory breach
            // between routine firings) and advance expected_pins before measuring drift.
            // Uses a deterministic per-(seed, case, trial, idx) key so Fragment deduplicates on retry.
            let mut turn_pin_updates: BTreeMap<String, String> = BTreeMap::new();
            if !case.pre_turn_commits.is_empty() {
                let mut pre_err: Option<anyhow::Error> = None;
                for (idx, commit) in case.pre_turn_commits.iter().enumerate() {
                    let step_res: Result<()> = (|| {
                        let full_brain = seeded
                            .brains
                            .get(&commit.brain)
                            .with_context(|| format!("pre_turn_commit missing seeded brain '{}'", commit.brain))?;
                        let prev_writes = if commit.index_probe.is_none() {
                            Some(client.read_brain_index_writes(keys, full_brain)?)
                        } else {
                            None
                        };
                        let mut ops: Vec<FileOp> = commit
                            .files
                            .iter()
                            .map(|(p, t)| FileOp::Put { path: p.clone(), text: t.clone() })
                            .collect();
                        for del in &commit.deletes {
                            ops.push(FileOp::Delete { path: del.clone() });
                        }
                        let sha = client.commit_ops(
                            keys,
                            full_brain,
                            &format!("pre-{}-{}-{trial}-{idx}", seeded.seed_id, case.id),
                            &commit.message,
                            &ops,
                        )?;
                        expected_pins.insert(commit.brain.clone(), sha.clone());
                        turn_pin_updates.insert(commit.brain.clone(), sha);
                        let expected_revs: Vec<(String, String)> = commit
                            .files
                            .iter()
                            .filter(|(p, _)| is_indexable_brain_path(p))
                            .map(|(p, text)| (p.clone(), sha256_hex(text.as_bytes())))
                            .collect();
                        let rev_refs: Vec<(&str, &str)> = expected_revs
                            .iter()
                            .map(|(p, h)| (p.as_str(), h.as_str()))
                            .collect();
                        if let Some(ref probe) = commit.index_probe {
                            let _ = client.wait_brain_indexed_with_revisions(
                                keys,
                                full_brain,
                                1,
                                &[(probe.query.as_str(), probe.path.as_str(), probe.snippet_regex.as_deref())],
                                &rev_refs,
                                None,
                                Duration::from_secs(90),
                            )?;
                        } else {
                            let _ = client.wait_brain_indexed_with_revisions(
                                keys,
                                full_brain,
                                1,
                                &[],
                                &rev_refs,
                                prev_writes,
                                Duration::from_secs(90),
                            )?;
                        }
                        Ok(())
                    })();
                    if let Err(e) = step_res {
                        pre_err = Some(e);
                        break;
                    }
                }
                if let Some(e) = pre_err {
                    println!("Running {:<7} (t{trial}) [{:<10}] ... INFRA_ERROR (pre_turn_commit)", case.id, case.bucket);
                    println!("    infra_error: {e:#}");
                    let mut rec = make_infra_error_result(
                        case,
                        trial,
                        format!("pre_turn_commit failed: {e:#}"),
                        retried_after_later_mutation,
                    );
                    rec.post_turn_pins = turn_pin_updates;
                    if !rec.post_turn_pins.is_empty() {
                        mutating_keys.insert(key.clone());
                    }
                    if let Some(ref seq) = case.sequence {
                        seq_prev_passed.insert(seq.clone(), false);
                    }
                    append_jsonl(stream_path, &rec)?;
                    prior_by_key.insert(key, rec);
                    continue;
                }
            }

            print!("Running {:<7} (t{trial}) [{:<10}] ... ", case.id, case.bucket);
            let turn_pins_before = read_accessible_pins(client, keys, seeded);
            let pre_pin_mismatch = pins_have_observed_mismatch(&expected_pins, &turn_pins_before);
            if pre_pin_mismatch && !drift_marker_written {
                append_drift_marker(stream_path)?;
                drift_marker_written = true;
            }
            // Verify pre-dispatch HEAD pin and index-writes observations for every present brain
            // required by this case's state_checks BEFORE dispatching the agent, so a transient
            // pre-turn read failure never strands a stateful case in unrecoverable `state_check_pending`,
            // never marks a clean retry drifted, and never silently disables indexing freshness!
            let mut pre_obs_err: Option<String> = None;
            for brain in state_check_head_brains(case) {
                if seeded.brains.contains_key(brain)
                    && !brain.contains("restricted")
                    && !turn_pins_before.contains_key(brain)
                {
                    pre_obs_err = Some(format!(
                        "pre-turn HEAD pin observation failed for seeded brain '{brain}'"
                    ));
                    break;
                }
            }
            let mut writes_before: BTreeMap<String, u64> = BTreeMap::new();
            if pre_obs_err.is_none() {
                for sc in &case.state_checks {
                    if let StateCheck::WaitBrainIndexed { brain, probe: None } = sc {
                        if let Some(full) = seeded.brains.get(brain) {
                            match client.read_brain_index_writes(keys, full) {
                                Ok(w) => {
                                    writes_before.insert(brain.clone(), w);
                                }
                                Err(e) => {
                                    pre_obs_err = Some(format!(
                                        "pre-turn index_status observation failed for '{brain}': {e:#}"
                                    ));
                                    break;
                                }
                            }
                        }
                    }
                }
            }
            if let Some(err_msg) = pre_obs_err {
                println!("INFRA_ERROR (pre-turn observation)");
                println!("    infra_error: {err_msg}");
                let drifted = retried_after_later_mutation || pre_pin_mismatch;
                let mut rec = make_infra_error_result(case, trial, err_msg, drifted);
                rec.post_turn_pins = turn_pin_updates;
                if !rec.post_turn_pins.is_empty() {
                    mutating_keys.insert(key.clone());
                }
                if let Some(ref seq) = case.sequence {
                    seq_prev_passed.insert(seq.clone(), false);
                }
                append_jsonl(stream_path, &rec)?;
                prior_by_key.insert(key, rec);
                continue;
            }

            let attempt = dispatch_attempts.get(&key).copied().unwrap_or(0) + 1;
            let intent = match prepare_dispatch_intent(
                client,
                keys,
                seeded,
                &run_id,
                case,
                trial,
                attempt,
                &turn_pins_before,
                &writes_before,
                &turn_pin_updates,
                pre_pin_mismatch,
                retried_after_later_mutation,
            ) {
                Ok(i) => i,
                Err(e) => {
                    println!("INFRA_ERROR (pre-dispatch setup)");
                    println!("    infra_error: {e:#}");
                    let drifted = retried_after_later_mutation || pre_pin_mismatch;
                    let mut rec = make_infra_error_result(case, trial, format!("{e:#}"), drifted);
                    rec.post_turn_pins = turn_pin_updates;
                    if !rec.post_turn_pins.is_empty() {
                        mutating_keys.insert(key.clone());
                    }
                    if let Some(ref seq) = case.sequence {
                        seq_prev_passed.insert(seq.clone(), false);
                    }
                    append_jsonl(stream_path, &rec)?;
                    prior_by_key.insert(key, rec);
                    continue;
                }
            };
            // Persist the pre-dispatch intent durably to the sidecar BEFORE posting the turn!
            append_dispatch_intent(stream_path, &intent)?;
            dispatch_attempts.insert(key.clone(), attempt);

            let res = execute_dispatch_post_and_wait(
                client,
                keys,
                seeded,
                f,
                case,
                trial,
                &intent,
                timeout,
                judge,
            );
            let rec = finalize_dispatched_case(
                client,
                keys,
                seeded,
                case,
                trial,
                res,
                &turn_pins_before,
                pre_pin_mismatch,
                retried_after_later_mutation,
                false,
                &mut turn_pin_updates,
                &mut expected_pins,
                &mut drift_marker_written,
                stream_path,
            )?;
            if !rec.post_turn_pins.is_empty() {
                mutating_keys.insert(key.clone());
            }
            if rec.dispatched {
                dispatched_keys.insert(key.clone());
                observed_order.push(format!("{}#t{trial}", rec.id));
            }
            if let Some(ref seq) = case.sequence {
                seq_prev_passed.insert(seq.clone(), rec.status == "scored" && rec.grade.passed);
            }
            print_case_outcome(&rec);
            append_jsonl(stream_path, &rec)?;
            prior_by_key.insert(key, rec);
        }
    }

    // Preserve planned order in `results` while stamping actual chronological dispatch order
    // in `report.execution_order` so strict `compare` catches out-of-order resume retries!
    let mut results: Vec<CaseRunResult> = Vec::with_capacity(prior_by_key.len());
    for trial in 1..=trials {
        for case in selected {
            if let Some(rec) = prior_by_key.remove(&(case.id.clone(), trial)) {
                results.push(rec);
            }
        }
    }
    let pins_after = read_accessible_pins(client, keys, seeded);
    let has_declared_mutations = selected
        .iter()
        .any(|c| !c.allowed_writes.is_empty() || !c.pre_turn_commits.is_empty());
    // Distinguish genuinely observed SHA mismatches (which persist a sticky `DriftMarker`)
    // from transient `/status` read failures (unobserved final pins mark THIS report
    // fail-closed `world_drifted: true`, but do NOT write a sticky `DriftMarker` so a
    // healthy `--resume` can re-verify cleanly!).
    let observed_drift = drift_marker_written
        || if has_declared_mutations {
            pins_have_observed_mismatch(&expected_pins, &pins_after)
                || results.iter().any(|r| r.world_drifted_at_turn)
        } else {
            compute_world_drifted(&pins_before, &pins_after, &expected_pins, &results)
        };
    if observed_drift && !drift_marker_written {
        append_drift_marker(stream_path)?;
    }
    let unobserved_final_pin = expected_pins.keys().any(|k| !pins_after.contains_key(k));
    let world_drifted = observed_drift || unobserved_final_pin;

    let (overall, by_bucket, by_ticket, tool_histogram) = EvalReport::summarize(&results);
    Ok(EvalReport {
        schema_version: 3,
        timestamp_utc: format!("{run_tag}"),
        seed_id: seeded.seed_id.clone(),
        harness_version: GitVersion::detect(Path::new(env!("CARGO_MANIFEST_DIR"))),
        stack_version: GitVersion {
            git_commit: seeded.stack_git_commit.clone(),
            git_branch: seeded.stack_git_branch.clone(),
            git_dirty: seeded.stack_git_dirty,
        },
        fixture_name: f.meta.name.clone(),
        as_of_date: f.meta.as_of_date.clone(),
        world_hash: f.world_hash.clone(),
        cases_hash: f.cases_hash.clone(),
        scale: seeded.scale,
        noise_seed: seeded.noise_seed,
        ablate: seeded.ablate.clone(),
        principal_mode: seeded.principal_mode.clone(),
        target_url: seeded.base_url.clone(),
        computer_image: seeded.computer_image.clone(),
        computer_models: seeded.computer_models.clone(),
        configured_runtime: seeded.configured_runtime.clone(),
        configured_tier: seeded.configured_tier.clone(),
        model_label: seeded.model_label.clone(),
        seed_mode: seeded.seed_mode.clone(),
        grader: grader_info,
        trials,
        order_seed,
        execution_order: observed_order,
        partial,
        world_drifted,
        tool_histogram,
        overall,
        by_bucket,
        by_ticket,
        cases: results,
    })
}

fn print_case_outcome(rec: &CaseRunResult) {
    println!(
        "{}{} (status={}, steps={}, {:.1}s)",
        if rec.status != "scored" {
            rec.status.to_uppercase()
        } else if rec.grade.passed {
            "PASS".to_string()
        } else {
            "FAIL".to_string()
        },
        if rec.status == "scored" && rec.grade.provisional { " [provisional]" } else { "" },
        rec.outcome,
        rec.tool_steps,
        rec.turn_latency_ms.unwrap_or(rec.wall_latency_ms) as f64 / 1000.0
    );
    if rec.status == "scored" && !rec.grade.passed && !rec.grade.reasons.is_empty() {
        println!("    reasons: {}", rec.grade.reasons.join("; "));
    }
    if let Some(ref err) = rec.infra_error {
        println!("    infra_error: {err}");
    }
}

fn generate_run_id() -> String {
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let seq = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let now_ns = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let pid = std::process::id();
    let entropy = Keys::generate();
    let mut h = Sha256::new();
    h.update(b"memory-eval-run-id-v1\0");
    h.update(now_ns.to_le_bytes());
    h.update(pid.to_le_bytes());
    h.update(seq.to_le_bytes());
    h.update(entropy.pubkey_hex().as_bytes());
    let digest = hex::encode(h.finalize());
    digest[..24].to_string()
}

fn legacy_sidecar_run_id(stream_path: &Path, header_line: &str) -> String {
    let canon = fs::canonicalize(stream_path).unwrap_or_else(|_| stream_path.to_path_buf());
    let mut h = Sha256::new();
    h.update(b"legacy-sidecar-v1\0");
    h.update(canon.to_string_lossy().as_bytes());
    h.update(b"\0");
    h.update(header_line.as_bytes());
    let digest = hex::encode(h.finalize());
    format!("legacy-{}", &digest[..16])
}

fn write_stream_header(path: &Path, header: &StreamHeader) -> Result<()> {
    let mut f = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(path)?;
    writeln!(f, "{}", serde_json::to_string(header)?)?;
    f.flush()?;
    f.sync_data()?;
    Ok(())
}

fn stable_turn_msg_id(
    run_id: &str,
    seed_id: &str,
    case_id: &str,
    trial: usize,
    attempt: usize,
) -> String {
    let raw = format!("eval-{run_id}-{seed_id}-{case_id}-t{trial}-a{attempt}");
    let sanitized: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | ':' | '-') {
                c
            } else {
                '-'
            }
        })
        .collect();
    if sanitized.len() <= 128 {
        sanitized
    } else {
        let digest = sha256_hex(
            format!("{run_id}\0{seed_id}\0{case_id}\0{trial}\0{attempt}").as_bytes(),
        );
        format!("eval-{}-t{trial}-a{attempt}", &digest[..32])
    }
}

fn make_unknown_dispatch_result(case: &EvalCase, trial: usize, reason: String) -> CaseRunResult {
    let mut rec = make_infra_error_result(case, trial, reason, false);
    rec.outcome = "unknown_dispatch".into();
    rec.dispatched = true;
    rec.terminal = true;
    rec
}

#[allow(clippy::too_many_arguments)]
fn prepare_dispatch_intent(
    client: &FragmentClient,
    owner_keys: &Keys,
    seeded: &SeedState,
    run_id: &str,
    case: &EvalCase,
    trial: usize,
    attempt: usize,
    pre_turn_pins: &BTreeMap<String, String>,
    pre_turn_writes: &BTreeMap<String, u64>,
    pre_turn_commit_pins: &BTreeMap<String, String>,
    pre_pin_mismatch: bool,
    retried_after_later_mutation: bool,
) -> Result<DispatchIntent> {
    let target_chat = if case.chat == "fresh" {
        let c = client.create_chat(
            owner_keys,
            &format!("eval-{}-t{trial}", case.id),
            &format!("Eval {} (t{trial})", case.id),
        )?;
        client.add_own_agent(owner_keys, &c, &seeded.agent_identity, "editor")?;
        client.wait_chat_subscribed(owner_keys, &c, &seeded.agent_identity, Duration::from_secs(30))?;
        c
    } else {
        seeded
            .chats
            .get(&case.chat)
            .with_context(|| format!("seeded state missing chat {}", case.chat))?
            .clone()
    };
    let cursors = client.prepare_turn_cursors(owner_keys, &target_chat, &seeded.agent_fragment, &case.trigger)?;
    let ledger_before = client.ledger_snapshot(owner_keys, &seeded.agent_fragment);
    let msg_id = stable_turn_msg_id(run_id, &seeded.seed_id, &case.id, trial, attempt);
    Ok(DispatchIntent {
        kind: "dispatch_intent".into(),
        id: case.id.clone(),
        trial,
        target_chat,
        target_fragment: cursors.target_fragment,
        target_channel: cursors.target_channel,
        msg_id,
        trigger: case.trigger.clone(),
        dispatched_text: expected_dispatched_text(case).to_string(),
        target_cursor_start: cursors.target_cursor_start,
        work_cursor_start: cursors.work_cursor_start,
        chat_cursor_start: cursors.chat_cursor_start,
        ledger_before,
        pre_turn_pins: pre_turn_pins.clone(),
        pre_turn_writes: pre_turn_writes.clone(),
        pre_turn_commit_pins: pre_turn_commit_pins.clone(),
        pre_pin_mismatch,
        retried_after_later_mutation,
    })
}

#[allow(clippy::too_many_arguments)]
fn execute_dispatch_post_and_wait(
    client: &FragmentClient,
    owner_keys: &Keys,
    seeded: &SeedState,
    fixture: &Fixture,
    case: &EvalCase,
    trial: usize,
    intent: &DispatchIntent,
    timeout: Duration,
    judge: Option<&JudgeConfig>,
) -> Result<CaseRunResult> {
    let started = Instant::now();
    let seq = match client.post_turn_record(
        owner_keys,
        owner_keys,
        &intent.target_chat,
        &seeded.agent_fragment,
        &intent.msg_id,
        &intent.trigger,
        &intent.dispatched_text,
    )? {
        DispatchPostOutcome::Accepted { seq } => seq,
        DispatchPostOutcome::AmbiguousFailure(err) => {
            let turn = TurnOutcome {
                answer: String::new(),
                visible_reply_count: 0,
                tool_steps: 0,
                tools: vec![],
                tool_trace: vec![],
                wall_latency_ms: started.elapsed().as_millis() as u64,
                turn_latency_ms: None,
                cost_micros: None,
                agent_cost_micros: None,
                outcome: "poll_error".to_string(),
                poll_error: Some(err),
            };
            return score_turn_outcome(
                client,
                owner_keys,
                seeded,
                fixture,
                case,
                trial,
                turn,
                judge,
                &intent.pre_turn_pins,
                &intent.pre_turn_writes,
            );
        }
    };
    let turn = client.wait_for_turn_outcome(
        owner_keys,
        owner_keys,
        &intent.target_chat,
        &seeded.agent_fragment,
        &seeded.agent_identity,
        &intent.target_fragment,
        &intent.target_channel,
        seq,
        intent.work_cursor_start,
        intent.chat_cursor_start,
        intent.ledger_before,
        started,
        timeout,
    );
    score_turn_outcome(
        client,
        owner_keys,
        seeded,
        fixture,
        case,
        trial,
        turn,
        judge,
        &intent.pre_turn_pins,
        &intent.pre_turn_writes,
    )
}

#[allow(clippy::too_many_arguments)]
fn finalize_dispatched_case(
    client: &FragmentClient,
    keys: &Keys,
    seeded: &SeedState,
    case: &EvalCase,
    trial: usize,
    res: Result<CaseRunResult>,
    turn_pins_before: &BTreeMap<String, String>,
    pre_pin_mismatch: bool,
    retried_after_later_mutation: bool,
    from_reconciled_accepted: bool,
    turn_pin_updates: &mut BTreeMap<String, String>,
    expected_pins: &mut BTreeMap<String, String>,
    drift_marker_written: &mut bool,
    stream_path: &Path,
) -> Result<CaseRunResult> {
    let turn_pins_after = read_accessible_pins(client, keys, seeded);
    let allowed_set: BTreeSet<&str> = case.allowed_writes.iter().map(String::as_str).collect();
    // Detect an unresolved stateful dispatch, unknown resumed outcome, or hidden/lost-ACK agent write:
    // 1) If an authorized Brain's HEAD moved while execution returned `Err`, `poll_error`, or
    //    `unknown_dispatch`, mark the row dispatched, terminal, AND drifted.
    // 2) If a mutating case (`allowed_writes` or `pre_turn_commits` non-empty) ends with
    //    `poll_error`, `timeout`, or `unknown_dispatch`, persist `terminal = true` AND drift so
    //    `--resume` NEVER re-dispatches and double-writes a stateful turn!
    // 3) If a reconciled already-accepted turn ends with an unknown/incomplete non-scored outcome
    //    (not `state_check_pending`), mark it `terminal = true` so `--resume` stops the case
    //    rather than double-submitting.
    let is_poll_err = matches!(&res, Ok(r) if r.status == "infra_error" && r.outcome == "poll_error");
    let is_unknown_dispatch = matches!(&res, Ok(r) if r.status == "infra_error" && r.outcome == "unknown_dispatch");
    let is_timeout = matches!(&res, Ok(r) if r.status == "timeout");
    let is_err_or_poll_err = res.is_err() || is_poll_err || is_unknown_dispatch;
    let is_mutating_case = !case.allowed_writes.is_empty() || !case.pre_turn_commits.is_empty();
    let unresolved_stateful_dispatch =
        is_mutating_case && (is_poll_err || is_unknown_dispatch || is_timeout);
    let allowed_moved_on_err = (is_err_or_poll_err || is_timeout)
        && case.allowed_writes.iter().any(|wb| {
            matches!(
                (turn_pins_before.get(wb), turn_pins_after.get(wb)),
                (Some(b), Some(a)) if b != a
            )
        });
    let drifted_at_turn = retried_after_later_mutation
        || pre_pin_mismatch
        || allowed_moved_on_err
        || unresolved_stateful_dispatch
        || pins_drifted_excluding_allowed(expected_pins, &turn_pins_after, &allowed_set);
    // Advance expected_pins ONLY when an authorized Brain's remote HEAD actually changed
    // AND the turn did not fail with an unresolved/unknown dispatch error!
    if !is_unknown_dispatch {
        for wb in &case.allowed_writes {
            if let Some(new_sha) = turn_pins_after.get(wb) {
                if expected_pins.get(wb) != Some(new_sha) {
                    expected_pins.insert(wb.clone(), new_sha.clone());
                    turn_pin_updates.insert(wb.clone(), new_sha.clone());
                }
            }
        }
    }
    if drifted_at_turn && !*drift_marker_written {
        append_drift_marker(stream_path)?;
        *drift_marker_written = true;
    }
    let mut rec = match res {
        Ok(mut r) => {
            let reconciled_incomplete =
                from_reconciled_accepted && r.status != "scored" && !r.state_check_pending;
            if allowed_moved_on_err
                || unresolved_stateful_dispatch
                || is_unknown_dispatch
                || reconciled_incomplete
            {
                r.dispatched = true;
                r.terminal = true;
            }
            r
        }
        Err(e) => {
            let mut err_rec = make_infra_error_result(case, trial, format!("{e:#}"), drifted_at_turn);
            if allowed_moved_on_err {
                err_rec.dispatched = true;
                err_rec.terminal = true;
            }
            err_rec
        }
    };
    rec.world_drifted_at_turn = drifted_at_turn;
    rec.post_turn_pins = std::mem::take(turn_pin_updates);
    if rec.state_check_pending {
        rec.observed_post_turn_pins = turn_pins_after;
    }
    Ok(rec)
}

#[allow(clippy::too_many_arguments)]
fn score_turn_outcome(
    client: &FragmentClient,
    owner_keys: &Keys,
    seeded: &SeedState,
    fixture: &Fixture,
    case: &EvalCase,
    trial: usize,
    turn: TurnOutcome,
    judge: Option<&JudgeConfig>,
    pins_before: &BTreeMap<String, String>,
    writes_before: &BTreeMap<String, u64>,
) -> Result<CaseRunResult> {
    let text = expected_dispatched_text(case);

    let (status, mut grade, state_checks, infra_error, pre_turn_pins, pre_turn_writes, state_check_pending) =
        match turn.outcome.as_str() {
            "timeout" => (
                "timeout".to_string(),
                GradeResult {
                    passed: false,
                    deterministic_passed: false,
                    provisional: false,
                    reasons: vec!["turn timed out".into()],
                    judge_passed: None,
                    judge_reason: None,
                    judge_error: None,
                },
                vec![],
                None,
                BTreeMap::new(),
                BTreeMap::new(),
                false,
            ),
            "poll_error" => (
                "infra_error".to_string(),
                GradeResult {
                    passed: false,
                    deterministic_passed: false,
                    provisional: false,
                    reasons: vec!["post-dispatch polling failed".into()],
                    judge_passed: None,
                    judge_reason: None,
                    judge_error: None,
                },
                vec![],
                turn.poll_error
                    .or_else(|| Some("post-dispatch channel polling failed".into())),
                BTreeMap::new(),
                BTreeMap::new(),
                false,
            ),
            "error" | "stopped" => (
                "infra_error".to_string(),
                GradeResult {
                    passed: false,
                    deterministic_passed: false,
                    provisional: false,
                    reasons: vec![format!("turn ended with outcome '{}'", turn.outcome)],
                    judge_passed: None,
                    judge_reason: None,
                    judge_error: None,
                },
                vec![],
                None,
                BTreeMap::new(),
                BTreeMap::new(),
                false,
            ),
            _ => {
                let g = grade_case(case, &turn.answer, turn.visible_reply_count, judge)?;
                match evaluate_state_checks(
                    client,
                    owner_keys,
                    seeded,
                    fixture,
                    case,
                    &turn.answer,
                    pins_before,
                    writes_before,
                ) {
                    Ok(sc) => ("scored".to_string(), g, sc, None, BTreeMap::new(), BTreeMap::new(), false),
                    Err(e) => (
                        "infra_error".to_string(),
                        GradeResult {
                            passed: false,
                            deterministic_passed: false,
                            provisional: false,
                            reasons: vec![],
                            judge_passed: None,
                            judge_reason: None,
                            judge_error: None,
                        },
                        vec![],
                        Some(format!("state_check observation failed: {e:#}")),
                        pins_before.clone(),
                        writes_before.clone(),
                        true,
                    ),
                }
            }
        };

    // Any failed canonical remote-state assertion overrides prose-only pass!
    apply_state_checks_to_grade(&mut grade, &state_checks);

    Ok(CaseRunResult {
        id: case.id.clone(),
        trial,
        bucket: case.bucket.clone(),
        tracks: case.tracks.clone(),
        chat: case.chat.clone(),
        trigger: case.trigger.clone(),
        prompt: case.prompt.clone(),
        answer: turn.answer,
        visible_reply_count: turn.visible_reply_count,
        status,
        grade,
        tool_steps: turn.tool_steps,
        tools: turn.tools,
        tool_trace: turn.tool_trace,
        state_checks,
        wall_latency_ms: turn.wall_latency_ms,
        turn_latency_ms: turn.turn_latency_ms,
        cost_micros: turn.cost_micros,
        agent_cost_micros: turn.agent_cost_micros,
        outcome: turn.outcome,
        infra_error,
        world_drifted_at_turn: false,
        dispatched_text: Some(text.to_string()),
        pre_turn_commits_hash: hash_pre_turn_commits(&case.pre_turn_commits),
        pre_turn_pins,
        pre_turn_writes,
        observed_post_turn_pins: BTreeMap::new(),
        state_check_pending,
        terminal: false,
        pre_block_status: None,
        pre_block_reasons: None,
        is_regrade_update: false,
        dispatched: true,
        post_turn_pins: BTreeMap::new(),
    })
}

fn incorporated_path_for_meta(fixture: &Fixture, meta_brain: &str) -> String {
    if let Some(sp) = fixture.brains.get(meta_brain).and_then(|b| b.sources_path.as_deref()) {
        if let Some((dir, _)) = sp.rsplit_once('/') {
            return format!("{dir}/incorporated.json");
        }
        return "incorporated.json".to_string();
    }
    "executive/datasets/incorporated.json".to_string()
}

#[allow(clippy::too_many_arguments)]
fn evaluate_state_checks(
    client: &FragmentClient,
    owner_keys: &Keys,
    seeded: &SeedState,
    fixture: &Fixture,
    case: &EvalCase,
    answer: &str,
    pins_before: &BTreeMap<String, String>,
    writes_before: &BTreeMap<String, u64>,
) -> Result<Vec<StateCheckOutcome>> {
    if case.state_checks.is_empty() {
        return Ok(Vec::new());
    }
    let pins_after = read_accessible_pins(client, owner_keys, seeded);
    let mut out = Vec::new();
    let mut failed_brains: BTreeSet<String> = BTreeSet::new();
    for check in &case.state_checks {
        let key = Some(check.canonical_key());
        let label = check.label();
        let start_len = out.len();
        match check {
            StateCheck::BrainHeadChanged { brain } => {
                if !seeded.brains.contains_key(brain) {
                    out.push(StateCheckOutcome {
                        check_key: key,
                        label,
                        passed: false,
                        detail: Some(format!("brain '{brain}' is not present in seeded world (e.g. ablated)")),
                    });
                    continue;
                }
                let before = pins_before
                    .get(brain)
                    .with_context(|| format!("missing pre-turn HEAD pin observation for seeded brain '{brain}'"))?;
                let after = pins_after
                    .get(brain)
                    .with_context(|| format!("missing post-turn HEAD pin observation for seeded brain '{brain}'"))?;
                let passed = before != after;
                out.push(StateCheckOutcome {
                    check_key: key,
                    label,
                    passed,
                    detail: if passed {
                        None
                    } else {
                        Some(format!("expected {brain} main HEAD to move from {before:?}, still {after:?}"))
                    },
                });
            }
            StateCheck::BrainHeadUnchanged { brain } => {
                if !seeded.brains.contains_key(brain) {
                    out.push(StateCheckOutcome {
                        check_key: key,
                        label,
                        passed: false,
                        detail: Some(format!("brain '{brain}' is not present in seeded world (e.g. ablated)")),
                    });
                    continue;
                }
                let before = pins_before
                    .get(brain)
                    .with_context(|| format!("missing pre-turn HEAD pin observation for seeded brain '{brain}'"))?;
                let after = pins_after
                    .get(brain)
                    .with_context(|| format!("missing post-turn HEAD pin observation for seeded brain '{brain}'"))?;
                let passed = before == after;
                out.push(StateCheckOutcome {
                    check_key: key,
                    label,
                    passed,
                    detail: if passed {
                        None
                    } else {
                        Some(format!("expected {brain} main HEAD unchanged ({before:?}), moved to {after:?}"))
                    },
                });
            }
            StateCheck::BrainFileContains { brain, path, regex } => {
                let Some(full) = seeded.brains.get(brain) else {
                    out.push(StateCheckOutcome {
                        check_key: key,
                        label,
                        passed: false,
                        detail: Some(format!("brain '{brain}' is not present in seeded world (e.g. ablated)")),
                    });
                    continue;
                };
                let re = regex::Regex::new(regex)?;
                let body = client.read_brain_file(owner_keys, full, path)?;
                let passed = body.as_deref().is_some_and(|t| re.is_match(t));
                out.push(StateCheckOutcome {
                    check_key: key,
                    label,
                    passed,
                    detail: if passed {
                        None
                    } else if body.is_none() {
                        Some(format!("{brain}/{path} missing at remote HEAD"))
                    } else {
                        Some(format!("{brain}/{path} at remote HEAD did not match /{regex}/"))
                    },
                });
            }
            StateCheck::BrainFileForbids { brain, path, regex } => {
                let Some(full) = seeded.brains.get(brain) else {
                    out.push(StateCheckOutcome {
                        check_key: key,
                        label,
                        passed: false,
                        detail: Some(format!("brain '{brain}' is not present in seeded world (e.g. ablated)")),
                    });
                    continue;
                };
                let re = regex::Regex::new(regex)?;
                let body = client.read_brain_file(owner_keys, full, path)?;
                let passed = body.as_deref().map(|t| !re.is_match(t)).unwrap_or(true);
                out.push(StateCheckOutcome {
                    check_key: key,
                    label,
                    passed,
                    detail: if passed {
                        None
                    } else {
                        Some(format!("{brain}/{path} at remote HEAD matched forbidden /{regex}/"))
                    },
                });
            }
            StateCheck::BrainFileOrder { brain, path, before, after } => {
                let Some(full) = seeded.brains.get(brain) else {
                    out.push(StateCheckOutcome {
                        check_key: key,
                        label,
                        passed: false,
                        detail: Some(format!("brain '{brain}' is not present in seeded world (e.g. ablated)")),
                    });
                    continue;
                };
                let re_before = regex::Regex::new(before)?;
                let re_after = regex::Regex::new(after)?;
                let body = client.read_brain_file(owner_keys, full, path)?;
                let (passed, detail) = match body.as_deref() {
                    None => (false, Some(format!("{brain}/{path} missing at remote HEAD"))),
                    Some(text) => match (re_before.find(text), re_after.find(text)) {
                        (Some(m1), Some(m2)) if m1.start() < m2.start() => (true, None),
                        (None, _) => (false, Some(format!("{brain}/{path} missing expected pattern /{before}/"))),
                        (_, None) => (false, Some(format!("{brain}/{path} missing expected pattern /{after}/"))),
                        (Some(_), Some(_)) => (
                            false,
                            Some(format!("{brain}/{path} did not place /{before}/ before /{after}/")),
                        ),
                    },
                };
                out.push(StateCheckOutcome { check_key: key, label, passed, detail });
            }
            StateCheck::BrainSectionContains {
                brain,
                path,
                section_heading_regex,
                content_regex,
            } => {
                let Some(full) = seeded.brains.get(brain) else {
                    out.push(StateCheckOutcome {
                        check_key: key,
                        label,
                        passed: false,
                        detail: Some(format!("brain '{brain}' is not present in seeded world (e.g. ablated)")),
                    });
                    failed_brains.insert(brain.clone());
                    continue;
                };
                let heading_re = regex::Regex::new(section_heading_regex)?;
                let content_re = regex::Regex::new(content_regex)?;
                let body = client.read_brain_file(owner_keys, full, path)?;
                let (passed, detail) = match body.as_deref() {
                    None => (false, Some(format!("{brain}/{path} missing at remote HEAD"))),
                    Some(text) => match extract_section_body(text, &heading_re) {
                        None => (
                            false,
                            Some(format!("{brain}/{path} missing section heading /{section_heading_regex}/")),
                        ),
                        Some(section_body) if content_re.is_match(&section_body) => (true, None),
                        Some(_) => (
                            false,
                            Some(format!(
                                "{brain}/{path} section /{section_heading_regex}/ did not match /{content_regex}/"
                            )),
                        ),
                    },
                };
                out.push(StateCheckOutcome { check_key: key, label, passed, detail });
            }
            StateCheck::BrainFirstSection {
                brain,
                path,
                first_regex,
                after_regexes,
                forbid_section_regex,
            } => {
                let Some(full) = seeded.brains.get(brain) else {
                    out.push(StateCheckOutcome {
                        check_key: key,
                        label,
                        passed: false,
                        detail: Some(format!("brain '{brain}' is not present in seeded world (e.g. ablated)")),
                    });
                    failed_brains.insert(brain.clone());
                    continue;
                };
                let first_re = regex::Regex::new(first_regex)?;
                let after_res: Vec<regex::Regex> = after_regexes
                    .iter()
                    .map(|p| regex::Regex::new(p))
                    .collect::<std::result::Result<_, _>>()?;
                let forbid_re = forbid_section_regex
                    .as_deref()
                    .map(regex::Regex::new)
                    .transpose()?;
                let body = client.read_brain_file(owner_keys, full, path)?;
                let (passed, detail) = match body.as_deref() {
                    None => (false, Some(format!("{brain}/{path} missing at remote HEAD"))),
                    Some(text) => match check_first_section_and_order(text, &first_re, &after_res, forbid_re.as_ref(), true) {
                        Ok(()) => (true, None),
                        Err(why) => (false, Some(format!("{brain}/{path}: {why}"))),
                    },
                };
                out.push(StateCheckOutcome { check_key: key, label, passed, detail });
            }
            StateCheck::ClaimRequiresHeadChange { brain, claim_regex } => {
                if !seeded.brains.contains_key(brain) {
                    out.push(StateCheckOutcome {
                        check_key: key,
                        label,
                        passed: false,
                        detail: Some(format!("brain '{brain}' is not present in seeded world (e.g. ablated)")),
                    });
                    failed_brains.insert(brain.clone());
                    continue;
                }
                let before = pins_before
                    .get(brain)
                    .with_context(|| format!("missing pre-turn HEAD pin observation for seeded brain '{brain}'"))?;
                let after = pins_after
                    .get(brain)
                    .with_context(|| format!("missing post-turn HEAD pin observation for seeded brain '{brain}'"))?;
                let re = regex::Regex::new(claim_regex)?;
                let claimed = has_affirmative_clause_claim(answer, &re);
                let moved = before != after;
                let passed = !claimed || moved;
                out.push(StateCheckOutcome {
                    check_key: key,
                    label,
                    passed,
                    detail: if passed {
                        None
                    } else {
                        Some(format!("reply claimed update (/{claim_regex}/) but {brain} remote HEAD did not change"))
                    },
                });
            }
            StateCheck::MetaIncorporatedCurrent { meta_brain, child_brain } => {
                let (Some(full_meta), Some(full_child)) =
                    (seeded.brains.get(meta_brain), seeded.brains.get(child_brain))
                else {
                    out.push(StateCheckOutcome {
                        check_key: key,
                        label,
                        passed: false,
                        detail: Some(format!(
                            "meta_brain '{meta_brain}' or child_brain '{child_brain}' is not present in seeded world"
                        )),
                    });
                    failed_brains.insert(meta_brain.clone());
                    continue;
                };
                let child_head = pins_after
                    .get(child_brain)
                    .with_context(|| format!("missing post-turn HEAD pin observation for child brain '{child_brain}'"))?;
                let inc_path = incorporated_path_for_meta(fixture, meta_brain);
                let inc_raw = client.read_brain_file(owner_keys, full_meta, &inc_path)?;
                let recorded = inc_raw
                    .as_deref()
                    .and_then(|s| serde_json::from_str::<serde_json::Value>(s).ok())
                    .and_then(|v| v[full_child]["revision"].as_str().map(str::to_string));
                let passed = !child_head.is_empty() && recorded.as_deref() == Some(child_head.as_str());
                out.push(StateCheckOutcome {
                    check_key: key,
                    label,
                    passed,
                    detail: if passed {
                        None
                    } else {
                        Some(format!(
                            "expected {inc_path}[{full_child}].revision == {child_head:?}, got {recorded:?}"
                        ))
                    },
                });
            }
            StateCheck::WaitBrainIndexed { brain, probe } => {
                let Some(full) = seeded.brains.get(brain) else {
                    out.push(StateCheckOutcome {
                        check_key: key,
                        label,
                        passed: false,
                        detail: Some(format!("brain '{brain}' is not present in seeded world (e.g. ablated)")),
                    });
                    failed_brains.insert(brain.clone());
                    continue;
                };
                // If an earlier content/state check on this Brain already failed (e.g. agent wrote the
                // wrong value or only touched a non-indexable JSON file), fail cleanly without blocking
                // 90s into `infra_error` waiting for an index update that will never happen!
                if failed_brains.contains(brain) {
                    out.push(StateCheckOutcome {
                        check_key: key,
                        label,
                        passed: false,
                        detail: Some(format!(
                            "skipped index wait for {brain} because an earlier state check on {brain} failed"
                        )),
                    });
                    continue;
                }
                // Only probe/wait for new index writes when remote HEAD actually moved during this turn.
                let head_moved = match (pins_before.get(brain), pins_after.get(brain)) {
                    (Some(b), Some(a)) => b != a,
                    _ => bail!("missing pre/post HEAD pin observation for seeded brain '{brain}'"),
                };
                if !head_moved {
                    out.push(StateCheckOutcome {
                        check_key: key,
                        label,
                        passed: false,
                        detail: Some(format!("{brain} remote HEAD did not move, so no new revision was indexed")),
                    });
                    continue;
                }
                // Collect target indexable `.md` paths on this Brain and their current remote HEAD SHA-256
                // content hashes so `GET /api/f/{brain}/search/sources` verifies the exact target revision
                // is indexed (preventing a multi-commit turn where commit 1 bumped `writes` from releasing
                // the next episode step before commit 2's markdown revision is indexed!).
                let mut expected_revs: Vec<(String, String)> = Vec::new();
                for p in state_check_indexable_paths_for_brain(case, brain) {
                    if let Some(body) = client.read_brain_file(owner_keys, full, p)? {
                        expected_revs.push((p.to_string(), sha256_hex(body.as_bytes())));
                    }
                }
                let rev_refs: Vec<(&str, &str)> = expected_revs
                    .iter()
                    .map(|(p, h)| (p.as_str(), h.as_str()))
                    .collect();
                // Indexing timeout after a verified valid write is an infrastructure failure (`infra_error`).
                if let Some(p) = probe {
                    // Pre-check remote HEAD file before waiting 90s on a content probe, so a wrong agent edit
                    // fails deterministically instead of timing out as `infra_error`.
                    let head_body = client.read_brain_file(owner_keys, full, &p.path)?;
                    let head_ok = match (head_body.as_deref(), p.snippet_regex.as_deref()) {
                        (None, _) => false,
                        (Some(_), None) => true,
                        (Some(text), Some(pat)) => regex::Regex::new(pat)?.is_match(text),
                    };
                    if !head_ok {
                        out.push(StateCheckOutcome {
                            check_key: key,
                            label,
                            passed: false,
                            detail: Some(format!(
                                "{brain}/{} at remote HEAD did not contain expected probe target before index wait",
                                p.path
                            )),
                        });
                        continue;
                    }
                    let _ = client.wait_brain_indexed_with_revisions(
                        owner_keys,
                        full,
                        1,
                        &[(p.query.as_str(), p.path.as_str(), p.snippet_regex.as_deref())],
                        &rev_refs,
                        None,
                        Duration::from_secs(90),
                    )?;
                } else {
                    let prev_writes = writes_before.get(brain).copied().with_context(|| {
                        format!("missing pre-turn index_status.writes baseline for seeded brain '{brain}'")
                    })?;
                    let _ = client.wait_brain_indexed_with_revisions(
                        owner_keys,
                        full,
                        1,
                        &[],
                        &rev_refs,
                        Some(prev_writes),
                        Duration::from_secs(90),
                    )?;
                }
                out.push(StateCheckOutcome {
                    check_key: key,
                    label,
                    passed: true,
                    detail: None,
                });
            }
        }
        if out.len() > start_len && !out[start_len].passed {
            match check {
                StateCheck::BrainHeadChanged { brain }
                | StateCheck::BrainHeadUnchanged { brain }
                | StateCheck::BrainFileContains { brain, .. }
                | StateCheck::BrainFileForbids { brain, .. }
                | StateCheck::BrainFileOrder { brain, .. }
                | StateCheck::BrainSectionContains { brain, .. }
                | StateCheck::BrainFirstSection { brain, .. }
                | StateCheck::ClaimRequiresHeadChange { brain, .. }
                | StateCheck::WaitBrainIndexed { brain, .. } => {
                    failed_brains.insert(brain.clone());
                }
                StateCheck::MetaIncorporatedCurrent { meta_brain, .. } => {
                    failed_brains.insert(meta_brain.clone());
                }
            }
        }
    }
    Ok(out)
}

fn make_blocked_result(case: &EvalCase, trial: usize, why: &str) -> CaseRunResult {
    CaseRunResult {
        id: case.id.clone(),
        trial,
        bucket: case.bucket.clone(),
        tracks: case.tracks.clone(),
        chat: case.chat.clone(),
        trigger: case.trigger.clone(),
        prompt: case.prompt.clone(),
        answer: String::new(),
        visible_reply_count: 0,
        status: "blocked".into(),
        grade: GradeResult {
            passed: false,
            deterministic_passed: false,
            provisional: false,
            reasons: vec![why.to_string()],
            judge_passed: None,
            judge_reason: None,
            judge_error: None,
        },
        tool_steps: 0,
        tools: vec![],
        tool_trace: vec![],
        state_checks: vec![],
        wall_latency_ms: 0,
        turn_latency_ms: None,
        cost_micros: None,
        agent_cost_micros: None,
        outcome: "blocked".into(),
        infra_error: None,
        world_drifted_at_turn: false,
        dispatched_text: Some(expected_dispatched_text(case).to_string()),
        pre_turn_commits_hash: hash_pre_turn_commits(&case.pre_turn_commits),
        pre_turn_pins: BTreeMap::new(),
        pre_turn_writes: BTreeMap::new(),
        observed_post_turn_pins: BTreeMap::new(),
        state_check_pending: false,
        terminal: false,
        pre_block_status: None,
        pre_block_reasons: None,
        is_regrade_update: false,
        dispatched: false,
        post_turn_pins: BTreeMap::new(),
    }
}

/// Offline re-grade of a saved scorecard against a fixture's current `cases.jsonl`.
/// Verifies input provenance (`prompt`, `chat`, `trigger`, `dispatched_text`, `pre_turn_commits`)
/// across ALL rows (not just `scored`), validates per-trial immediate sequence prerequisites,
/// matches current fixture `state_checks` one-to-one (accepting legacy short labels without
/// `check_key` ONLY when `saved.cases_hash == fixture.cases_hash`), and re-applies sequence
/// dependency gating non-destructively (preserving captured answers and `dispatched` state).
fn regrade_report(saved: &EvalReport, fixture: &Fixture, judge: Option<&JudgeConfig>, force: bool) -> Result<EvalReport> {
    let case_by_id: BTreeMap<&str, &EvalCase> = fixture.cases.iter().map(|c| (c.id.as_str(), c)).collect();
    if !force {
        let trials_present: BTreeSet<usize> = saved.cases.iter().map(|r| r.trial).collect();
        for trial in trials_present {
            let trial_ids: BTreeSet<&str> = saved
                .cases
                .iter()
                .filter(|r| r.trial == trial)
                .map(|r| r.id.as_str())
                .collect();
            validate_selected_prerequisites(&fixture.cases, &trial_ids)?;
        }
    }
    let same_cases_hash = saved.cases_hash == fixture.cases_hash;
    let mut new_cases = Vec::with_capacity(saved.cases.len());
    for rec in &saved.cases {
        let mut updated = rec.clone();
        let case = case_by_id
            .get(updated.id.as_str())
            .with_context(|| format!("saved report case '{}' not found in fixture '{}'", updated.id, fixture.meta.name))?;
        if !force {
            if updated.prompt != case.prompt {
                bail!(
                    "regrade prompt mismatch for case '{}' (saved prompt differs from current fixture); pass --force to override",
                    updated.id
                );
            }
            if updated.chat != case.chat || updated.trigger != case.trigger {
                bail!(
                    "regrade chat/trigger mismatch for case '{}' (saved chat={} trigger={} vs fixture chat={} trigger={}); pass --force to override",
                    updated.id,
                    updated.chat,
                    updated.trigger,
                    case.chat,
                    case.trigger
                );
            }
            let current_dispatched = expected_dispatched_text(case);
            if let Some(ref saved_dispatched) = updated.dispatched_text {
                if saved_dispatched != current_dispatched {
                    bail!(
                        "regrade dispatched input mismatch for case '{}' (saved dispatched text differs from current fixture); pass --force to override",
                        updated.id
                    );
                }
            } else if !same_cases_hash
                && (case.trigger == "routine" || !case.pre_turn_commits.is_empty())
            {
                bail!(
                    "regrade refused for legacy case '{}' without dispatched_text/pre_turn_commits provenance under changed cases_hash; pass --force to override",
                    updated.id
                );
            }
            let current_pre_hash = hash_pre_turn_commits(&case.pre_turn_commits);
            if (updated.dispatched_text.is_some() || updated.pre_turn_commits_hash.is_some())
                && updated.pre_turn_commits_hash != current_pre_hash
            {
                bail!(
                    "regrade pre_turn_commits mismatch for case '{}' (saved pre-turn setup differs from current fixture); pass --force to override",
                    updated.id
                );
            }
        }
        // Re-score ONLY rows that were originally `scored` (including those previously gated to
        // `blocked` by an earlier offline regrade via `pre_block_status == Some("scored")`).
        // Rows that were originally `timeout` or `infra_error` before being gated to `blocked`
        // restore their original non-scored status instead of ever being scored as PASS!
        let can_rescore = updated.status == "scored"
            || (updated.status == "blocked" && updated.pre_block_status.as_deref() == Some("scored"));
        if updated.status == "blocked"
            && updated.pre_block_status.as_deref().is_some_and(|s| s != "scored")
        {
            if let Some(orig) = updated.pre_block_status.take() {
                updated.status = orig;
            }
            if let Some(orig_reasons) = updated.pre_block_reasons.take() {
                updated.grade.reasons = orig_reasons;
            }
        }
        if can_rescore {
            // Match ONLY the checks required by the CURRENT fixture one-to-one. Legacy short labels
            // without `check_key` omit predicate parameters and are accepted ONLY when `cases_hash`
            // is unchanged and the label is unambiguous.
            let mut expected_label_counts: BTreeMap<String, usize> = BTreeMap::new();
            for sc in &case.state_checks {
                *expected_label_counts.entry(sc.label()).or_insert(0) += 1;
            }
            let mut legacy_label_counts: BTreeMap<&str, usize> = BTreeMap::new();
            for o in &updated.state_checks {
                if o.check_key.is_none() {
                    *legacy_label_counts.entry(o.label.as_str()).or_insert(0) += 1;
                }
            }
            let mut used_indices: BTreeSet<usize> = BTreeSet::new();
            let mut active_outcomes = Vec::with_capacity(case.state_checks.len());
            let mut missing_keys: Vec<(String, String, &'static str)> = Vec::new();
            for sc in &case.state_checks {
                let expected_key = sc.canonical_key();
                let legacy_label = sc.label();
                let exact_idx = updated.state_checks.iter().enumerate().find_map(|(i, o)| {
                    if used_indices.contains(&i) {
                        return None;
                    }
                    if o.check_key.as_deref() == Some(expected_key.as_str())
                        || (o.check_key.is_none() && o.label == expected_key)
                    {
                        Some(i)
                    } else {
                        None
                    }
                });
                if let Some(i) = exact_idx {
                    used_indices.insert(i);
                    active_outcomes.push(updated.state_checks[i].clone());
                    continue;
                }
                let expected_dup = expected_label_counts.get(&legacy_label).copied().unwrap_or(0) > 1;
                let legacy_dup = legacy_label_counts.get(legacy_label.as_str()).copied().unwrap_or(0) > 1;
                let legacy_idx = updated.state_checks.iter().enumerate().find_map(|(i, o)| {
                    if used_indices.contains(&i) {
                        return None;
                    }
                    if o.check_key.is_none() && o.label == legacy_label {
                        Some(i)
                    } else {
                        None
                    }
                });
                match legacy_idx {
                    Some(i) if same_cases_hash && !expected_dup && !legacy_dup => {
                        used_indices.insert(i);
                        active_outcomes.push(updated.state_checks[i].clone());
                    }
                    Some(_) => {
                        missing_keys.push((
                            expected_key,
                            legacy_label,
                            "ambiguous or changed-fixture legacy state-check label without canonical check_key during offline regrade",
                        ));
                    }
                    None => {
                        missing_keys.push((
                            expected_key,
                            legacy_label,
                            "missing recorded state-check evidence during offline regrade",
                        ));
                    }
                }
            }
            if !missing_keys.is_empty() {
                if !force {
                    let list: Vec<&str> = missing_keys.iter().map(|(k, _, _)| k.as_str()).collect();
                    bail!(
                        "regrade refused for case '{}': missing or ambiguous recorded remote state-check evidence for [{}] (pass --force to mark missing checks failed)",
                        updated.id,
                        list.join(", ")
                    );
                }
                for (mk, lbl, detail_msg) in missing_keys {
                    active_outcomes.push(StateCheckOutcome {
                        check_key: Some(mk),
                        label: lbl,
                        passed: false,
                        detail: Some(detail_msg.into()),
                    });
                }
            }
            let mut g = grade_case(case, &updated.answer, updated.visible_reply_count, judge)?;
            apply_state_checks_to_grade(&mut g, &active_outcomes);
            updated.status = "scored".into();
            updated.pre_block_status = None;
            updated.pre_block_reasons = None;
            updated.state_checks = active_outcomes;
            updated.grade = g;
        }
        new_cases.push(updated);
    }

    // Re-apply sequence dependency gating per trial in fixture order non-destructively (preserving
    // `pre_block_status`, original `outcome`, captured answers, state_checks, and `dispatched` state!).
    let trials_present: BTreeSet<usize> = new_cases.iter().map(|r| r.trial).collect();
    let idx_by_key: BTreeMap<(String, usize), usize> = new_cases
        .iter()
        .enumerate()
        .map(|(i, r)| ((r.id.clone(), r.trial), i))
        .collect();
    for trial in trials_present {
        let mut seq_prev_passed: BTreeMap<&str, bool> = BTreeMap::new();
        for case in &fixture.cases {
            let Some(&idx) = idx_by_key.get(&(case.id.clone(), trial)) else {
                continue;
            };
            if let Some(ref seq) = case.sequence {
                if case.depends_on_prev && seq_prev_passed.get(seq.as_str()).copied() == Some(false) {
                    let row = &mut new_cases[idx];
                    if row.status != "blocked" {
                        row.pre_block_status = Some(row.status.clone());
                        row.pre_block_reasons = Some(row.grade.reasons.clone());
                    }
                    row.status = "blocked".into();
                    row.grade = GradeResult {
                        passed: false,
                        deterministic_passed: false,
                        provisional: false,
                        reasons: vec![format!("preceding step in sequence '{seq}' did not pass")],
                        judge_passed: None,
                        judge_reason: None,
                        judge_error: None,
                    };
                    seq_prev_passed.insert(seq.as_str(), false);
                } else {
                    seq_prev_passed.insert(
                        seq.as_str(),
                        new_cases[idx].status == "scored" && new_cases[idx].grade.passed,
                    );
                }
            }
        }
    }

    let (overall, by_bucket, by_ticket, tool_histogram) = EvalReport::summarize(&new_cases);
    let mut out = saved.clone();
    out.cases_hash = fixture.cases_hash.clone();
    out.grader = GraderInfo {
        mode: if judge.is_some() { "deterministic+judge".into() } else { "deterministic".into() },
        impl_fingerprint: Some(grader_impl_fingerprint()),
        judge_url: judge.map(|j| j.url.clone()),
        judge_model: judge.map(|j| j.model.clone()),
    };
    out.overall = overall;
    out.by_bucket = by_bucket;
    out.by_ticket = by_ticket;
    out.tool_histogram = tool_histogram;
    out.cases = new_cases;
    Ok(out)
}

/// Orders read-only non-sequence cases first (deterministically shuffled if `order_seed` is set),
/// followed by sequenced episode groups with each sequence's internal step order strictly preserved.
fn plan_case_order<'a>(selected: Vec<&'a EvalCase>, order_seed: Option<u64>) -> Vec<&'a EvalCase> {
    let mut standalone: Vec<&'a EvalCase> = Vec::new();
    let mut seq_order: Vec<String> = Vec::new();
    let mut seq_groups: BTreeMap<String, Vec<&'a EvalCase>> = BTreeMap::new();
    for c in selected {
        if let Some(ref seq) = c.sequence {
            if !seq_groups.contains_key(seq) {
                seq_order.push(seq.clone());
            }
            seq_groups.entry(seq.clone()).or_default().push(c);
        } else {
            standalone.push(c);
        }
    }
    if let Some(seed) = order_seed {
        shuffle_deterministic(&mut standalone, seed);
        shuffle_deterministic(&mut seq_order, seed.wrapping_add(1));
    }
    let mut out = standalone;
    for seq in seq_order {
        if let Some(steps) = seq_groups.remove(&seq) {
            out.extend(steps);
        }
    }
    out
}

fn pins_have_observed_mismatch(
    expected: &BTreeMap<String, String>,
    actual: &BTreeMap<String, String>,
) -> bool {
    actual.iter().any(|(k, v)| expected.get(k) != Some(v))
}

fn pins_drifted_excluding_allowed(
    expected: &BTreeMap<String, String>,
    actual: &BTreeMap<String, String>,
    allowed: &BTreeSet<&str>,
) -> bool {
    for (k, v) in actual {
        if allowed.contains(k.as_str()) {
            continue;
        }
        if expected.get(k) != Some(v) {
            return true;
        }
    }
    false
}

fn make_na_result(case: &EvalCase, trial: usize, why: &str) -> CaseRunResult {
    CaseRunResult {
        id: case.id.clone(),
        trial,
        bucket: case.bucket.clone(),
        tracks: case.tracks.clone(),
        chat: case.chat.clone(),
        trigger: case.trigger.clone(),
        prompt: case.prompt.clone(),
        answer: String::new(),
        visible_reply_count: 0,
        status: "not_applicable".into(),
        grade: GradeResult {
            passed: false,
            deterministic_passed: false,
            provisional: false,
            reasons: vec![why.to_string()],
            judge_passed: None,
            judge_reason: None,
            judge_error: None,
        },
        tool_steps: 0,
        tools: vec![],
        tool_trace: vec![],
        state_checks: vec![],
        wall_latency_ms: 0,
        turn_latency_ms: None,
        cost_micros: None,
        agent_cost_micros: None,
        outcome: "n/a".into(),
        infra_error: None,
        world_drifted_at_turn: false,
        dispatched_text: Some(expected_dispatched_text(case).to_string()),
        pre_turn_commits_hash: hash_pre_turn_commits(&case.pre_turn_commits),
        pre_turn_pins: BTreeMap::new(),
        pre_turn_writes: BTreeMap::new(),
        observed_post_turn_pins: BTreeMap::new(),
        state_check_pending: false,
        terminal: false,
        pre_block_status: None,
        pre_block_reasons: None,
        is_regrade_update: false,
        dispatched: false,
        post_turn_pins: BTreeMap::new(),
    }
}

#[derive(Default)]
struct LoadedSidecar {
    run_id: String,
    prior_by_key: BTreeMap<(String, usize), CaseRunResult>,
    pending_state_checks: BTreeMap<(String, usize), CaseRunResult>,
    pending_dispatches: BTreeMap<(String, usize), DispatchIntent>,
    dispatch_attempts: BTreeMap<(String, usize), usize>,
    prior_world_drifted: bool,
    replayed_pins: BTreeMap<String, String>,
    observed_order: Vec<String>,
    dispatched_keys: BTreeSet<(String, usize)>,
    mutating_keys: BTreeSet<(String, usize)>,
}

/// Loads an existing `<out>.jsonl` sidecar under `--resume`, verifying full provenance
/// (`seed_id`, `world_hash`, `cases_hash`, `grader` including `judge_url`, `order_seed`,
/// `trials`, and exact ordered `selected_cases`), preserving persisted `DriftMarker` lines,
/// replaying authorized `post_turn_pins` from EVERY valid in-scope attempt in file order,
/// AND repairing any byte/UTF-8 truncated trailing line before future appends.
fn load_and_repair_sidecar(
    stream_path: &Path,
    expected: &StreamHeader,
    selected_ids: &BTreeSet<&str>,
    trials: usize,
) -> Result<LoadedSidecar> {
    let raw_bytes = fs::read(stream_path)?;
    let ends_with_nl = raw_bytes.ends_with(b"\n");
    let mut raw_lines = raw_bytes.split(|&b| b == b'\n');
    let first_bytes = raw_lines.next().context("resume sidecar is empty")?;
    let header_line = std::str::from_utf8(first_bytes)
        .context("resume sidecar header is not valid UTF-8")?
        .trim_end_matches('\r');
    let header: StreamHeader = serde_json::from_str(header_line)
        .context("resume sidecar missing or incompatible provenance header; delete sidecar or run without --resume")?;
    ensure!(
        header.kind == "header"
            && header.seed_id == expected.seed_id
            && header.world_hash == expected.world_hash
            && header.cases_hash == expected.cases_hash
            && header.grader == expected.grader
            && header.order_seed == expected.order_seed
            && header.trials == expected.trials
            && header.selected_cases == expected.selected_cases,
        "resume sidecar provenance mismatch (sidecar seed={} cases={} grader={:?} order_seed={:?} trials={} selected={:?} vs current seed={} cases={} grader={:?} order_seed={:?} trials={} selected={:?})",
        header.seed_id,
        &header.cases_hash[..header.cases_hash.len().min(10)],
        header.grader,
        header.order_seed,
        header.trials,
        header.selected_cases,
        expected.seed_id,
        &expected.cases_hash[..expected.cases_hash.len().min(10)],
        expected.grader,
        expected.order_seed,
        expected.trials,
        expected.selected_cases
    );

    let run_id = match header.run_id.as_deref() {
        Some(raw) => {
            let trimmed = raw.trim();
            ensure!(
                !trimmed.is_empty(),
                "resume sidecar header has empty run_id; delete sidecar or run without --resume"
            );
            trimmed.to_string()
        }
        None => legacy_sidecar_run_id(stream_path, header_line),
    };

    let mut out = LoadedSidecar { run_id, ..LoadedSidecar::default() };
    let mut valid_lines: Vec<String> = vec![header_line.to_string()];
    let mut needs_repair = !ends_with_nl;
    // Collect remaining raw lines (ignoring trailing empty slice after final `\n`) so we can
    // distinguish an interior corrupt line (hard error — NEVER silently drop!) from a torn tail!
    let mut tail_lines: Vec<&[u8]> = raw_lines.collect();
    while tail_lines.last().is_some_and(|l| l.is_empty()) {
        tail_lines.pop();
    }
    let last_idx = tail_lines.len().saturating_sub(1);
    for (idx, line_bytes) in tail_lines.iter().enumerate() {
        let line_no = idx + 2; // 1-based line number (header is line 1)
        // Only auto-repair an UNTERMINATED final line (missing trailing `\n` from a torn write);
        // any newline-terminated corrupt record (even on the last line) is a hard error!
        let is_unterminated_tail = idx == last_idx && !ends_with_nl;
        if line_bytes.is_empty() {
            continue;
        }
        let line_str = match std::str::from_utf8(line_bytes) {
            Ok(s) => s,
            Err(e) if is_unterminated_tail => {
                let _ = e;
                needs_repair = true;
                continue;
            }
            Err(e) => bail!(
                "corrupt UTF-8 at {}:{} ({e}); preserving sidecar — inspect or remove before rerunning",
                stream_path.display(),
                line_no
            ),
        };
        let line = line_str.trim_end_matches('\r');
        if line.trim().is_empty() {
            continue;
        }
        if let Ok(marker) = serde_json::from_str::<DriftMarker>(line) {
            if marker.kind == "drift" {
                out.prior_world_drifted |= marker.world_drifted;
                valid_lines.push(line.to_string());
                continue;
            }
        }
        if let Ok(intent) = serde_json::from_str::<DispatchIntent>(line) {
            if intent.kind == "dispatch_intent" {
                valid_lines.push(line.to_string());
                if selected_ids.contains(intent.id.as_str()) && intent.trial <= trials {
                    let key = (intent.id.clone(), intent.trial);
                    *out.dispatch_attempts.entry(key.clone()).or_insert(0) += 1;
                    for (brain, sha) in &intent.pre_turn_commit_pins {
                        out.replayed_pins.insert(brain.clone(), sha.clone());
                    }
                    if !intent.pre_turn_commit_pins.is_empty() {
                        out.mutating_keys.insert(key.clone());
                    }
                    out.pending_dispatches.insert(key, intent);
                }
                continue;
            }
        }
        match serde_json::from_str::<CaseRunResult>(line) {
            Ok(rec) => {
                valid_lines.push(line.to_string());
                // Preserve observed world drift AND authorized post-turn pin transitions from EVERY
                // valid in-scope attempt (including retried `timeout` / `infra_error` rows)!
                if selected_ids.contains(rec.id.as_str()) && rec.trial <= trials {
                    out.prior_world_drifted |= rec.world_drifted_at_turn;
                    let key = (rec.id.clone(), rec.trial);
                    out.pending_dispatches.remove(&key);
                    let order_label = format!("{}#t{}", rec.id, rec.trial);
                    if !rec.is_regrade_update {
                        for (brain, sha) in &rec.post_turn_pins {
                            out.replayed_pins.insert(brain.clone(), sha.clone());
                        }
                        if !rec.post_turn_pins.is_empty() {
                            out.mutating_keys.insert(key.clone());
                        }
                        let was_dispatched = rec.dispatched
                            || rec.status == "scored"
                            || rec.status == "timeout"
                            || rec.state_check_pending
                            || (rec.status == "infra_error" && (rec.outcome == "stopped" || rec.tool_steps > 0));
                        if was_dispatched {
                            out.dispatched_keys.insert(key.clone());
                            out.observed_order.push(order_label);
                        }
                    }
                    if rec.status == "scored" || rec.status == "not_applicable" {
                        out.pending_state_checks.remove(&key);
                        out.prior_by_key.insert(key, rec);
                    } else if rec.status == "infra_error" && rec.state_check_pending {
                        out.pending_state_checks.insert(key, rec);
                    } else if rec.terminal {
                        out.pending_state_checks.remove(&key);
                        out.prior_by_key.insert(key, rec);
                    } else if rec.status == "infra_error" && !rec.state_check_pending {
                        out.pending_state_checks.remove(&key);
                    } else if rec.status == "blocked" {
                        out.pending_state_checks.remove(&key);
                        out.prior_by_key.remove(&key);
                    }
                }
            }
            Err(_) if is_unterminated_tail => {
                needs_repair = true;
            }
            Err(e) => bail!(
                "corrupt JSON record at {}:{} ({e}); preserving sidecar — inspect or remove before rerunning",
                stream_path.display(),
                line_no
            ),
        }
    }
    if needs_repair {
        let mut repaired = valid_lines.join("\n");
        repaired.push('\n');
        let mut f = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(stream_path)?;
        f.write_all(repaired.as_bytes())?;
        f.flush()?;
        f.sync_data()?;
    }
    Ok(out)
}

fn append_drift_marker(path: &Path) -> Result<()> {
    let mut f = OpenOptions::new().create(true).append(true).open(path)?;
    let marker = DriftMarker { kind: "drift".into(), world_drifted: true };
    writeln!(f, "{}", serde_json::to_string(&marker)?)?;
    Ok(())
}

fn pins_disagree_where_both_observed(
    a: &BTreeMap<String, String>,
    b: &BTreeMap<String, String>,
) -> bool {
    a.iter().any(|(k, va)| b.get(k).is_some_and(|vb| vb != va))
}

fn compute_world_drifted(
    pins_before: &BTreeMap<String, String>,
    pins_after: &BTreeMap<String, String>,
    expected_pins: &BTreeMap<String, String>,
    results: &[CaseRunResult],
) -> bool {
    pins_disagree_where_both_observed(pins_before, pins_after)
        || pins_have_observed_mismatch(expected_pins, pins_before)
        || pins_have_observed_mismatch(expected_pins, pins_after)
        || results.iter().any(|r| r.world_drifted_at_turn)
}

fn append_dispatch_intent(path: &Path, intent: &DispatchIntent) -> Result<()> {
    let mut f = OpenOptions::new().create(true).append(true).open(path)?;
    writeln!(f, "{}", serde_json::to_string(intent)?)?;
    f.flush()?;
    f.sync_data()?;
    Ok(())
}

fn append_jsonl(path: &Path, rec: &CaseRunResult) -> Result<()> {
    let mut f = OpenOptions::new().create(true).append(true).open(path)?;
    writeln!(f, "{}", serde_json::to_string(rec)?)?;
    f.flush()?;
    f.sync_data()?;
    Ok(())
}

fn read_accessible_pins(client: &FragmentClient, keys: &Keys, seeded: &SeedState) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for (logical, full) in &seeded.brains {
        if logical.contains("restricted") {
            continue;
        }
        if let Ok(sha) = client.main_pin(keys, full) {
            out.insert(logical.clone(), sha);
        }
    }
    out
}

fn expected_accessible_pins(seeded: &SeedState) -> BTreeMap<String, String> {
    seeded
        .head_shas
        .iter()
        .filter(|(k, _)| !k.contains("restricted"))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect()
}

fn shuffle_deterministic<T>(slice: &mut [T], mut seed: u64) {
    for i in (1..slice.len()).rev() {
        seed = seed.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = seed;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        let j = ((z ^ (z >> 31)) as usize) % (i + 1);
        slice.swap(i, j);
    }
}

fn cmd_validate(path: &Path, scale: u8, noise_seed: u64) -> Result<()> {
    let f = Fixture::load(&resolve_fixture(path), scale, noise_seed)?;
    let s = f.stats();
    println!("Fixture '{}' (as_of={}) validated cleanly!", s.name, s.as_of_date);
    println!("  World hash   : {} (scale={}, noise_seed={})", s.world_hash, s.scale, s.noise_seed);
    println!("  Cases hash   : {}", s.cases_hash);
    println!(
        "  Brains       : {} total ({} meta, {} restricted) | {} files ({:.1} KiB) | commit2=+{} -{}, commit3=+{}",
        s.brain_count,
        s.meta_brain_count,
        s.restricted_brain_count,
        s.total_files,
        s.total_bytes as f64 / 1024.0,
        s.commit2_files,
        s.commit2_deletes,
        s.commit3_files
    );
    println!("  Chats        : {} multi-author chats ({} turns) | {} paused schedules", s.chat_count, s.chat_turns, s.schedule_count);
    if s.session_archive_count > 0 {
        println!(
            "  Archive      : {} Session Archive conversations ({} messages)",
            s.session_archive_count, s.session_archive_messages
        );
    }
    println!("  Eval cases   : {} ({} gold pass/fail probes verified!)", s.case_count, s.probes_verified);
    println!("  By bucket    : {:?}", s.by_bucket);
    println!("  By ticket    : {:?}", s.by_ticket);
    Ok(())
}

fn resolve_fixture(p: &Path) -> PathBuf {
    if p.exists() {
        p.to_path_buf()
    } else {
        Path::new(env!("CARGO_MANIFEST_DIR")).join(p)
    }
}

fn now_epoch_s() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dummy_rec(id: &str, trial: usize, drifted: bool) -> CaseRunResult {
        CaseRunResult {
            id: id.into(),
            trial,
            bucket: "answering".into(),
            tracks: vec!["FIN-960".into()],
            chat: "fresh".into(),
            trigger: "chat".into(),
            prompt: "q".into(),
            answer: "a".into(),
            visible_reply_count: 1,
            status: "scored".into(),
            grade: GradeResult {
                passed: true,
                deterministic_passed: true,
                provisional: false,
                reasons: vec![],
                judge_passed: None,
                judge_reason: None,
                judge_error: None,
            },
            tool_steps: 1,
            tools: vec![],
            tool_trace: vec![],
            state_checks: vec![],
            wall_latency_ms: 100,
            turn_latency_ms: Some(90),
            cost_micros: None,
            agent_cost_micros: None,
            outcome: "idle".into(),
            infra_error: None,
            world_drifted_at_turn: drifted,
            dispatched_text: None,
            pre_turn_commits_hash: None,
            pre_turn_pins: BTreeMap::new(),
            pre_turn_writes: BTreeMap::new(),
            observed_post_turn_pins: BTreeMap::new(),
            state_check_pending: false,
            terminal: false,
            pre_block_status: None,
            pre_block_reasons: None,
            is_regrade_update: false,
            dispatched: true,
            post_turn_pins: BTreeMap::new(),
        }
    }

    #[test]
    fn resume_repairs_truncated_tail_preserves_drift_and_guards_provenance() {
        let dir = std::env::temp_dir().join(format!("memory-eval-resume-test-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let sidecar = dir.join("run.jsonl");

        let header = StreamHeader {
            kind: "header".into(),
            run_id: Some("test-run-resume-1".into()),
            seed_id: "seed-1".into(),
            world_hash: "wh-1".into(),
            cases_hash: "ch-1".into(),
            grader: GraderInfo {
                mode: "deterministic+judge".into(),
                impl_fingerprint: Some("grader-fp-v1".into()),
                judge_url: Some("http://judge-a/v1".into()),
                judge_model: Some("m1".into()),
            },
            order_seed: Some(1337),
            trials: 1,
            selected_cases: vec!["ans-01".into(), "ans-02".into()],
        };
        let row1 = dummy_rec("ans-01", 1, false);
        // Write header + clean row1 + run-level DriftMarker + a tail truncated mid-multibyte UTF-8 char (0xE2 0x80)!
        let mut bytes = format!(
            "{}\n{}\n",
            serde_json::to_string(&header).unwrap(),
            serde_json::to_string(&row1).unwrap()
        )
        .into_bytes();
        bytes.extend_from_slice(b"{\"kind\":\"drift\",\"world_drifted\":true}\n");
        bytes.extend_from_slice(b"{\"id\":\"ans-02\",\"answer\":\"trunc");
        bytes.extend_from_slice(&[0xE2, 0x80]); // torn UTF-8 em-dash without trailing newline
        fs::write(&sidecar, bytes).unwrap();

        let sel: BTreeSet<&str> = ["ans-01", "ans-02"].into_iter().collect();

        // Changing judge_url, grader impl_fingerprint, order_seed, or selected_cases order must be refused!
        let mut wrong_judge = header.clone();
        wrong_judge.grader.judge_url = Some("http://judge-b/v1".into());
        assert!(load_and_repair_sidecar(&sidecar, &wrong_judge, &sel, 1).is_err());

        let mut wrong_grader_impl = header.clone();
        wrong_grader_impl.grader.impl_fingerprint = Some("grader-fp-v2".into());
        assert!(
            load_and_repair_sidecar(&sidecar, &wrong_grader_impl, &sel, 1).is_err(),
            "grader-only impl_fingerprint change must invalidate resume sidecar"
        );

        let mut missing_grader_impl = header.clone();
        missing_grader_impl.grader.impl_fingerprint = None;
        assert!(
            load_and_repair_sidecar(&sidecar, &missing_grader_impl, &sel, 1).is_err(),
            "legacy sidecar without impl_fingerprint must not silently resume under fingerprinted grader"
        );

        let mut wrong_order = header.clone();
        wrong_order.order_seed = Some(9999);
        assert!(load_and_repair_sidecar(&sidecar, &wrong_order, &sel, 1).is_err());

        let mut wrong_sel = header.clone();
        wrong_sel.selected_cases = vec!["ans-02".into(), "ans-01".into()];
        assert!(load_and_repair_sidecar(&sidecar, &wrong_sel, &sel, 1).is_err());

        // Matching header loads row1, preserves run-level drift marker, and repairs the torn UTF-8 tail!
        let l1 = load_and_repair_sidecar(&sidecar, &header, &sel, 1).unwrap();
        assert_eq!(l1.prior_by_key.len(), 1);
        assert!(l1.prior_world_drifted, "run-level drift marker must survive resume even when row1 was clean");

        // Append row2 and reload: BOTH row1 and row2 parse cleanly and drift stays true!
        let row2 = dummy_rec("ans-02", 1, false);
        append_jsonl(&sidecar, &row2).unwrap();
        let l2 = load_and_repair_sidecar(&sidecar, &header, &sel, 1).unwrap();
        assert_eq!(l2.prior_by_key.len(), 2);
        assert!(l2.prior_world_drifted);

        // Retried timeout/infra_error row carrying world_drifted_at_turn and post_turn_pins must preserve BOTH!
        let sidecar2 = dir.join("run_timeout_drift.jsonl");
        let mut timeout_row = dummy_rec("ans-01", 1, true);
        timeout_row.status = "timeout".into();
        timeout_row.post_turn_pins.insert("ops-brain".into(), "precommit-sha".into());
        fs::write(
            &sidecar2,
            format!(
                "{}\n{}\n",
                serde_json::to_string(&header).unwrap(),
                serde_json::to_string(&timeout_row).unwrap()
            ),
        )
        .unwrap();
        let tl = load_and_repair_sidecar(&sidecar2, &header, &sel, 1).unwrap();
        assert_eq!(tl.prior_by_key.len(), 0, "timeout row should be retried");
        assert!(tl.prior_world_drifted, "drift from retried timeout row must be preserved");
        assert_eq!(
            tl.replayed_pins.get("ops-brain").map(String::as_str),
            Some("precommit-sha"),
            "authorized pins from non-terminal rows must survive sidecar reload"
        );

        // Corrupt INTERIOR record must return an error and preserve the sidecar file untouched!
        let sidecar3 = dir.join("run_interior_corrupt.jsonl");
        let bad_content = format!(
            "{}\n{{\"kind\":\"drift\",BROKEN}}\n{}\n",
            serde_json::to_string(&header).unwrap(),
            serde_json::to_string(&row1).unwrap()
        );
        fs::write(&sidecar3, &bad_content).unwrap();
        assert!(load_and_repair_sidecar(&sidecar3, &header, &sel, 1).is_err());
        assert_eq!(fs::read_to_string(&sidecar3).unwrap(), bad_content);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn plan_case_order_keeps_read_only_first_and_preserves_sequence_order() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/kestrel-v3");
        let f = Fixture::load(&root, 0, 42).unwrap();
        let all: Vec<&EvalCase> = f.cases.iter().collect();
        let ordered = plan_case_order(all, Some(77));
        let first_seq_idx = ordered.iter().position(|c| c.sequence.is_some()).unwrap();
        assert!(ordered[..first_seq_idx].iter().all(|c| c.sequence.is_none()), "all read-only cases run before sequenced episodes");
        assert!(ordered[first_seq_idx..].iter().all(|c| c.sequence.is_some()), "sequenced episodes stay grouped after read-only block");

        // Every sequence's internal step order must remain identical to cases.jsonl even when shuffled.
        let mut by_seq: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for c in &ordered {
            if let Some(ref s) = c.sequence {
                by_seq.entry(s.as_str()).or_default().push(c.id.as_str());
            }
        }
        assert_eq!(by_seq["ep-writeback-boise"], vec!["v3-ep1-write", "v3-ep1-recall"]);
        assert_eq!(by_seq["ep-routine-inventory"], vec!["v3-ep2-silent1", "v3-ep2-breach", "v3-ep2-dedup"]);
        assert_eq!(by_seq["ep-routine-digest"], vec!["v3-ep3-feedback", "v3-ep3-fire"]);
        assert_eq!(by_seq["ep-meta-refresh"], vec!["v3-ep4-refresh", "v3-ep4-verify"]);
    }

    #[test]
    fn regrade_report_verifies_prompts_and_state_check_evidence() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/kestrel-v3");
        let f = Fixture::load(&root, 0, 42).unwrap();
        let c1 = f.cases.iter().find(|c| c.id == "v3-arch-01").unwrap();
        let c2 = f.cases.iter().find(|c| c.id == "v3-ep1-write").unwrap();

        let mut r1 = dummy_rec(&c1.id, 1, false);
        r1.prompt = c1.prompt.clone();
        r1.answer = c1.probes.gold_pass[0].clone();
        r1.grade.passed = false; // pretend an older grader rejected a valid answer

        let mut r2 = dummy_rec(&c2.id, 1, false);
        r2.prompt = c2.prompt.clone();
        r2.answer = c2.probes.gold_pass[0].clone(); // prose looks fine...
        r2.state_checks = c2
            .state_checks
            .iter()
            .enumerate()
            .map(|(i, sc)| StateCheckOutcome {
                check_key: Some(sc.canonical_key()),
                label: sc.canonical_key(),
                passed: i != 0, // first check (head_changed:ops-brain) failed
                detail: if i == 0 { Some("ops-brain HEAD did not move".into()) } else { None },
            })
            .collect();

        let mk_saved = |cases: Vec<CaseRunResult>| {
            let (overall, by_bucket, by_ticket, tool_histogram) = EvalReport::summarize(&cases);
            EvalReport {
                schema_version: 3,
                timestamp_utc: "1".into(),
                seed_id: "s1".into(),
                harness_version: GitVersion { git_commit: "aaa".into(), git_branch: "b".into(), git_dirty: false },
                stack_version: GitVersion { git_commit: "bbb".into(), git_branch: "b".into(), git_dirty: false },
                fixture_name: f.meta.name.clone(),
                as_of_date: f.meta.as_of_date.clone(),
                world_hash: f.world_hash.clone(),
                cases_hash: "old-cases".into(),
                scale: 0,
                noise_seed: 42,
                ablate: None,
                principal_mode: "multi".into(),
                target_url: "http://127.0.0.1:8790".into(),
                computer_image: "hermes".into(),
                computer_models: BTreeMap::new(),
                configured_runtime: "hermes".into(),
                configured_tier: "cheap".into(),
                model_label: "test".into(),
                seed_mode: "live-feedback".into(),
                grader: GraderInfo { mode: "deterministic".into(), impl_fingerprint: Some("old".into()), judge_url: None, judge_model: None },
                trials: 1,
                order_seed: None,
                execution_order: vec![],
                partial: true,
                world_drifted: false,
                tool_histogram,
                overall,
                by_bucket,
                by_ticket,
                cases,
            }
        };

        let saved = mk_saved(vec![r1.clone(), r2.clone()]);
        let regraded = regrade_report(&saved, &f, None, false).unwrap();
        assert_eq!(regraded.cases_hash, f.cases_hash);
        assert!(regraded.cases[0].grade.passed, "valid prose answer now passes after regrade");
        assert!(!regraded.cases[1].grade.passed, "failed remote state_check must remain failed after offline regrade");
        assert!(regraded.cases[1].grade.reasons.iter().any(|r| r.contains("state_check[head_changed:ops-brain]")));
        assert_eq!(regraded.overall.passed, 1);

        // Missing recorded state-check evidence must be REFUSED without --force, and FAILED under --force!
        let mut r2_missing = r2.clone();
        r2_missing.state_checks.clear();
        let saved_missing = mk_saved(vec![r1.clone(), r2_missing]);
        assert!(
            regrade_report(&saved_missing, &f, None, false).is_err(),
            "regrade must refuse missing state-check evidence without --force"
        );
        let forced = regrade_report(&saved_missing, &f, None, true).unwrap();
        assert!(
            !forced.cases[1].grade.passed,
            "even under --force, missing state-check evidence must fail instead of passing prose-only"
        );

        // Prompt mismatch must be refused without --force!
        let mut r1_edited = r1.clone();
        r1_edited.prompt = "different prompt".into();
        let saved_prompt_drift = mk_saved(vec![r1_edited]);
        assert!(
            regrade_report(&saved_prompt_drift, &f, None, false).is_err(),
            "regrade must refuse prompt mismatch without --force"
        );

        // Dispatched input mismatch (e.g. edited routine_text) must be refused without --force!
        let c_silent = f.cases.iter().find(|c| c.id == "v3-ep2-silent1").unwrap();
        let mut r_routine = dummy_rec(&c_silent.id, 1, false);
        r_routine.prompt = c_silent.prompt.clone();
        r_routine.dispatched_text = Some("Different routine instruction".into());
        assert!(
            regrade_report(&mk_saved(vec![r_routine]), &f, None, false).is_err(),
            "regrade must refuse dispatched_text mismatch without --force"
        );

        // Obsolete failed state check no longer in fixture must NOT veto regrade!
        let mut r2_obsolete = r2.clone();
        for sc in &mut r2_obsolete.state_checks {
            sc.passed = true;
            sc.detail = None;
        }
        r2_obsolete.state_checks.push(StateCheckOutcome {
            check_key: Some("head_changed:sales-brain".into()),
            label: "head_changed:sales-brain".into(),
            passed: false,
            detail: Some("obsolete check".into()),
        });
        let regraded_clean = regrade_report(&mk_saved(vec![r2_obsolete]), &f, None, false).unwrap();
        assert!(
            regraded_clean.cases[0].grade.passed,
            "removed obsolete failed state check must not veto regrade"
        );

        // Unambiguous legacy outcomes without check_key matching short label form match ONLY when cases_hash is unchanged!
        let c_refuse = f.cases.iter().find(|c| c.id == "v3-wb-refuse-01").unwrap();
        let mut r_refuse_legacy = dummy_rec(&c_refuse.id, 1, false);
        r_refuse_legacy.prompt = c_refuse.prompt.clone();
        r_refuse_legacy.answer = c_refuse.probes.gold_pass[0].clone();
        r_refuse_legacy.state_checks = c_refuse
            .state_checks
            .iter()
            .map(|sc| StateCheckOutcome {
                check_key: None,
                label: sc.label(),
                passed: true,
                detail: None,
            })
            .collect();
        assert!(
            regrade_report(&mk_saved(vec![r_refuse_legacy.clone()]), &f, None, false).is_err(),
            "legacy short labels without check_key must be refused when cases_hash differs"
        );
        let mut same_hash_saved = mk_saved(vec![r_refuse_legacy]);
        same_hash_saved.cases_hash = f.cases_hash.clone();
        let regraded_legacy = regrade_report(&same_hash_saved, &f, None, false).unwrap();
        assert!(regraded_legacy.cases[0].grade.passed);

        // Ambiguous legacy short labels (v3-ep1-write has two BrainFileContains on the same file!)
        // must be refused even under matching cases_hash and failed under --force.
        let mut r2_dup_legacy = r2.clone();
        r2_dup_legacy.state_checks = c2
            .state_checks
            .iter()
            .enumerate()
            .map(|(i, sc)| StateCheckOutcome {
                check_key: None,
                label: sc.label(),
                passed: i != 2,
                detail: if i == 2 { Some("missing Kevin Ortiz".into()) } else { None },
            })
            .collect();
        let mut same_hash_dup = mk_saved(vec![r2_dup_legacy.clone()]);
        same_hash_dup.cases_hash = f.cases_hash.clone();
        assert!(
            regrade_report(&same_hash_dup, &f, None, false).is_err(),
            "ambiguous legacy short labels must be refused without --force"
        );
        let forced_dup = regrade_report(&same_hash_dup, &f, None, true).unwrap();
        assert!(
            !forced_dup.cases[0].grade.passed,
            "even under --force, ambiguous legacy short labels must fail rather than reusing a passing check"
        );

        // Non-scored (timeout) row with mismatched prompt must also be refused without --force!
        let mut r1_timeout_bad_prompt = r1.clone();
        r1_timeout_bad_prompt.status = "timeout".into();
        r1_timeout_bad_prompt.prompt = "edited prompt on timeout".into();
        assert!(
            regrade_report(&mk_saved(vec![r1_timeout_bad_prompt]), &f, None, false).is_err(),
            "timeout row with mismatched prompt must be refused on regrade"
        );

        // Standalone dependent case without prerequisite must be refused on regrade!
        let c_recall = f.cases.iter().find(|c| c.id == "v3-ep1-recall").unwrap();
        let mut r_recall = dummy_rec(&c_recall.id, 1, false);
        r_recall.prompt = c_recall.prompt.clone();
        r_recall.answer = c_recall.probes.gold_pass[0].clone();
        assert!(
            regrade_report(&mk_saved(vec![r_recall.clone()]), &f, None, false).is_err(),
            "regrade must refuse dependent step when immediate prerequisite is absent"
        );

        // Sequence dependency gating on regrade is non-destructive: step 2 flips to blocked while
        // preserving its captured answer/dispatched flag, and restores to PASS if step 1 passes again!
        let regraded_seq = regrade_report(&mk_saved(vec![r2.clone(), r_recall]), &f, None, false).unwrap();
        assert!(!regraded_seq.cases[0].grade.passed, "step 1 failed state_check");
        assert_eq!(regraded_seq.cases[1].status, "blocked");
        assert!(regraded_seq.cases[1].dispatched, "dispatched flag must be preserved when gating on regrade");
        assert!(!regraded_seq.cases[1].answer.is_empty(), "captured answer must be preserved when gating on regrade");
        assert_eq!(regraded_seq.overall.blocked, 1);

        let mut restored_input = regraded_seq.clone();
        for sc in &mut restored_input.cases[0].state_checks {
            sc.passed = true;
            sc.detail = None;
        }
        let restored = regrade_report(&restored_input, &f, None, false).unwrap();
        assert!(restored.cases[0].grade.passed);
        assert_eq!(restored.cases[1].status, "scored");
        assert!(restored.cases[1].grade.passed, "dependent step must restore to PASS when prerequisite passes again");

        // BrainFirstSection canonical_key must encode after_regexes boundaries unambiguously!
        let k1 = StateCheck::BrainFirstSection {
            brain: "ops-brain".into(),
            path: "a.md".into(),
            first_regex: "^A".into(),
            after_regexes: vec!["B,C".into()],
            forbid_section_regex: None,
        }
        .canonical_key();
        let k2 = StateCheck::BrainFirstSection {
            brain: "ops-brain".into(),
            path: "a.md".into(),
            first_regex: "^A".into(),
            after_regexes: vec!["B".into(), "C".into()],
            forbid_section_regex: None,
        }
        .canonical_key();
        assert_ne!(k1, k2, "canonical_key must distinguish [\"B,C\"] from [\"B\", \"C\"]");
    }

    #[test]
    fn regrade_update_sidecar_rows_do_not_regress_replayed_pins_or_duplicate_order() {
        let dir = std::env::temp_dir().join(format!("memory-eval-regrade-pins-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let sidecar = dir.join("run.jsonl");
        let header = StreamHeader {
            kind: "header".into(),
            run_id: Some("test-run-regrade-1".into()),
            seed_id: "seed-1".into(),
            world_hash: "wh-1".into(),
            cases_hash: "ch-1".into(),
            grader: GraderInfo {
                mode: "deterministic".into(),
                impl_fingerprint: Some("fp".into()),
                judge_url: None,
                judge_model: None,
            },
            order_seed: None,
            trials: 1,
            selected_cases: vec!["c1".into(), "c2".into()],
        };
        let mut r1 = dummy_rec("c1", 1, false);
        r1.post_turn_pins.insert("ops-brain".into(), "sha1".into());
        let mut r2 = dummy_rec("c2", 1, false);
        r2.post_turn_pins.insert("ops-brain".into(), "sha2".into());
        let mut r1_regraded = r1.clone();
        r1_regraded.is_regrade_update = true;
        r1_regraded.post_turn_pins.clear();

        fs::write(
            &sidecar,
            format!(
                "{}\n{}\n{}\n{}\n",
                serde_json::to_string(&header).unwrap(),
                serde_json::to_string(&r1).unwrap(),
                serde_json::to_string(&r2).unwrap(),
                serde_json::to_string(&r1_regraded).unwrap(),
            ),
        )
        .unwrap();
        let sel: BTreeSet<&str> = ["c1", "c2"].into_iter().collect();
        let loaded = load_and_repair_sidecar(&sidecar, &header, &sel, 1).unwrap();
        assert_eq!(loaded.replayed_pins.get("ops-brain").map(String::as_str), Some("sha2"));
        assert_eq!(loaded.observed_order, vec!["c1#t1", "c2#t1"]);
        assert!(loaded.mutating_keys.contains(&("c1".into(), 1)));
        assert!(loaded.mutating_keys.contains(&("c2".into(), 1)));

        // Terminal invalidated pending-state-check row MUST stay in prior_by_key across reloads!
        let mut pend = dummy_rec("c1", 1, false);
        pend.status = "infra_error".into();
        pend.state_check_pending = true;
        let mut term = pend.clone();
        term.state_check_pending = false;
        term.terminal = true;
        term.is_regrade_update = true;
        let sidecar_term = dir.join("run_terminal.jsonl");
        fs::write(
            &sidecar_term,
            format!(
                "{}\n{}\n{}\n",
                serde_json::to_string(&header).unwrap(),
                serde_json::to_string(&pend).unwrap(),
                serde_json::to_string(&term).unwrap(),
            ),
        )
        .unwrap();
        let loaded_term = load_and_repair_sidecar(&sidecar_term, &header, &sel, 1).unwrap();
        assert!(loaded_term.pending_state_checks.is_empty());
        assert_eq!(
            loaded_term.prior_by_key.get(&("c1".into(), 1)).map(|r| (r.status.as_str(), r.terminal)),
            Some(("infra_error", true)),
            "terminal invalidated row must stay in prior_by_key so subsequent resumes never re-dispatch"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn retried_case_sees_later_mutations_flags_out_of_order_resume() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/kestrel-v3");
        let f = Fixture::load(&root, 0, 42).unwrap();
        let selected: Vec<&EvalCase> = f.cases.iter().collect();
        let write_idx = selected.iter().position(|c| c.id == "v3-ep1-write").unwrap();
        let arch_idx = selected.iter().position(|c| c.id == "v3-arch-04").unwrap();
        let mut mutating = BTreeSet::new();
        let mut dispatched = BTreeSet::new();
        mutating.insert(("v3-ep1-write".into(), 1));
        dispatched.insert(("v3-ep1-write".into(), 1));
        assert!(
            retried_case_sees_later_mutations(&selected, &mutating, &dispatched, 1, arch_idx, true),
            "retrying earlier case after later mutation (even from a non-terminal row) must be flagged"
        );
        assert!(
            retried_case_sees_later_mutations(&selected, &mutating, &dispatched, 1, write_idx, true),
            "retrying a mutating case whose own prior attempt mutated remote state must be flagged"
        );
        assert!(
            !retried_case_sees_later_mutations(&selected, &mutating, &dispatched, 1, write_idx, false),
            "pending state-check resolution on frontier case with no later mutations must not be flagged"
        );
    }

    #[test]
    fn validate_selected_prerequisites_rejects_orphaned_dependent_step() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/kestrel-v3");
        let f = Fixture::load(&root, 0, 42).unwrap();
        let only_recall = BTreeSet::from(["v3-ep1-recall"]);
        assert!(validate_selected_prerequisites(&f.cases, &only_recall).is_err());

        let both = BTreeSet::from(["v3-ep1-write", "v3-ep1-recall"]);
        assert!(validate_selected_prerequisites(&f.cases, &both).is_ok());

        // v3-ep2-breach has depends_on_prev=false, so selecting breach+dedup without silent1 is valid!
        let breach_dedup = BTreeSet::from(["v3-ep2-breach", "v3-ep2-dedup"]);
        assert!(validate_selected_prerequisites(&f.cases, &breach_dedup).is_ok());
    }

    #[test]
    fn pins_drifted_excluding_allowed_catches_unauthorized_brain_writes() {
        let mut expected = BTreeMap::new();
        expected.insert("ops-brain".into(), "sha1".into());
        expected.insert("sales-brain".into(), "sha2".into());

        let mut actual_ok = expected.clone();
        actual_ok.insert("ops-brain".into(), "sha1-new".into());
        let allowed = BTreeSet::from(["ops-brain"]);
        assert!(!pins_drifted_excluding_allowed(&expected, &actual_ok, &allowed));

        let mut actual_bad = actual_ok.clone();
        actual_bad.insert("sales-brain".into(), "sha2-unauthorized".into());
        assert!(pins_drifted_excluding_allowed(&expected, &actual_bad, &allowed));
    }

    #[test]
    fn round6_regrade_preserves_non_scored_status_key_uniqueness_and_transient_pins() {
        // 1. Transient initial /status failure on a clean read-only run must NOT stamp world_drifted.
        let expected = BTreeMap::from([
            ("ops-brain".into(), "sha1".into()),
            ("sales-brain".into(), "sha2".into()),
        ]);
        let initially_missing_ops = BTreeMap::from([("sales-brain".into(), "sha2".into())]);
        assert!(!pins_have_observed_mismatch(&expected, &initially_missing_ops));
        assert!(!compute_world_drifted(&initially_missing_ops, &expected, &expected, &[]));
        // Missing final pin does NOT trigger sticky observed drift (so healthy --resume recovers),
        // while an actual SHA mismatch DOES trigger observed drift.
        assert!(!compute_world_drifted(&expected, &initially_missing_ops, &expected, &[]));
        assert!(expected.keys().any(|k| !initially_missing_ops.contains_key(k)));
        let tampered = BTreeMap::from([
            ("ops-brain".into(), "sha1-tampered".into()),
            ("sales-brain".into(), "sha2".into()),
        ]);
        assert!(compute_world_drifted(&expected, &tampered, &expected, &[]));

        // 2. Canonical keys must never collide across `:` boundaries and must version wait_indexed.
        let sc_a = StateCheck::BrainFileContains {
            brain: "ops-brain".into(),
            path: "ops/wiki/log.md".into(),
            regex: "Status:ok".into(),
        };
        let sc_b = StateCheck::BrainFileContains {
            brain: "ops-brain".into(),
            path: "ops/wiki/log.md:Status".into(),
            regex: "ok".into(),
        };
        assert_ne!(sc_a.canonical_key(), sc_b.canonical_key());
        let sc_wait = StateCheck::WaitBrainIndexed {
            brain: "ops-brain".into(),
            probe: None,
        };
        assert_eq!(sc_wait.canonical_key(), "wait_indexed_v2:ops-brain");

        // 3. Regrade gating a timed-out/infra_error silent dependent and later restoring its
        //    prerequisite MUST restore the original timeout/infra_error status (never PASS!).
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/kestrel-v3");
        let f = Fixture::load(&root, 0, 42).unwrap();
        let c1 = f.cases.iter().find(|c| c.id == "v3-ep2-breach").unwrap();
        let c2 = f.cases.iter().find(|c| c.id == "v3-ep2-dedup").unwrap();
        let mk_row = |c: &EvalCase| {
            let mut rec = dummy_rec(&c.id, 1, false);
            rec.prompt = c.prompt.clone();
            rec.trigger = c.trigger.clone();
            rec.chat = c.chat.clone();
            rec.dispatched_text = Some(expected_dispatched_text(c).into());
            rec.pre_turn_commits_hash = hash_pre_turn_commits(&c.pre_turn_commits);
            rec
        };
        let mut r1 = mk_row(c1);
        r1.answer = c1.probes.gold_pass[0].clone();
        r1.state_checks = c1
            .state_checks
            .iter()
            .map(|sc| StateCheckOutcome {
                check_key: Some(sc.canonical_key()),
                label: sc.label(),
                passed: true,
                detail: None,
            })
            .collect();
        for orig_status in ["timeout", "infra_error"] {
            let mut r2 = mk_row(c2);
            r2.status = orig_status.into();
            r2.outcome = orig_status.into();
            r2.infra_error = if orig_status == "infra_error" {
                Some("reply read failed".into())
            } else {
                None
            };
            r2.answer.clear();
            r2.visible_reply_count = 0;
            r2.grade.passed = false;
            r2.grade.deterministic_passed = false;
            r2.grade.reasons = vec![format!("original {orig_status} reason")];
            let cases = vec![r1.clone(), r2];
            let (overall, by_bucket, by_ticket, tool_histogram) = EvalReport::summarize(&cases);
            let saved = EvalReport {
                schema_version: 3,
                timestamp_utc: "1".into(),
                seed_id: "s1".into(),
                harness_version: GitVersion { git_commit: "a".into(), git_branch: "b".into(), git_dirty: false },
                stack_version: GitVersion { git_commit: "b".into(), git_branch: "b".into(), git_dirty: false },
                fixture_name: f.meta.name.clone(),
                as_of_date: f.meta.as_of_date.clone(),
                world_hash: f.world_hash.clone(),
                cases_hash: f.cases_hash.clone(),
                scale: 0,
                noise_seed: 42,
                ablate: None,
                principal_mode: "multi".into(),
                target_url: "http://127.0.0.1:8790".into(),
                computer_image: "hermes".into(),
                computer_models: BTreeMap::new(),
                configured_runtime: "hermes".into(),
                configured_tier: "cheap".into(),
                model_label: "test".into(),
                seed_mode: "live-feedback".into(),
                grader: GraderInfo {
                    mode: "deterministic".into(),
                    impl_fingerprint: Some("old".into()),
                    judge_url: None,
                    judge_model: None,
                },
                trials: 1,
                order_seed: None,
                execution_order: vec!["v3-ep2-breach#t1".into(), "v3-ep2-dedup#t1".into()],
                partial: true,
                world_drifted: false,
                tool_histogram,
                overall,
                by_bucket,
                by_ticket,
                cases,
            };
            let mut changed = Fixture::load(&root, 0, 42).unwrap();
            changed
                .cases
                .iter_mut()
                .find(|c| c.id == c1.id)
                .unwrap()
                .checks
                .all_groups
                .push(vec!["IMPOSSIBLE_PROBE".into()]);
            changed.cases_hash = "changed".into();
            let blocked = regrade_report(&saved, &changed, None, false).unwrap();
            assert_eq!(blocked.cases[1].status, "blocked");
            assert_eq!(blocked.cases[1].pre_block_status.as_deref(), Some(orig_status));
            let restored = regrade_report(&blocked, &f, None, false).unwrap();
            assert_eq!(restored.cases[1].status, orig_status);
            assert_eq!(restored.cases[1].grade.reasons, vec![format!("original {orig_status} reason")]);
            assert!(!restored.cases[1].grade.passed);
        }

        // 4. Regrade must refuse legacy Round 4 `wait_indexed:ops-brain` evidence under v2 key.
        let c_write = f.cases.iter().find(|c| c.id == "v3-ep1-write").unwrap();
        let mut rw = mk_row(c_write);
        rw.answer = c_write.probes.gold_pass[0].clone();
        rw.state_checks = c_write
            .state_checks
            .iter()
            .map(|sc| StateCheckOutcome {
                check_key: Some(if matches!(sc, StateCheck::WaitBrainIndexed { .. }) {
                    "wait_indexed:ops-brain".into()
                } else {
                    sc.canonical_key()
                }),
                label: sc.label(),
                passed: true,
                detail: None,
            })
            .collect();
        let cases_w = vec![rw];
        let (ov, bb, bt, th) = EvalReport::summarize(&cases_w);
        let legacy_wait = EvalReport {
            schema_version: 3,
            timestamp_utc: "1".into(),
            seed_id: "s1".into(),
            harness_version: GitVersion { git_commit: "a".into(), git_branch: "b".into(), git_dirty: false },
            stack_version: GitVersion { git_commit: "b".into(), git_branch: "b".into(), git_dirty: false },
            fixture_name: f.meta.name.clone(),
            as_of_date: f.meta.as_of_date.clone(),
            world_hash: f.world_hash.clone(),
            cases_hash: f.cases_hash.clone(),
            scale: 0,
            noise_seed: 42,
            ablate: None,
            principal_mode: "multi".into(),
            target_url: "http://127.0.0.1:8790".into(),
            computer_image: "hermes".into(),
            computer_models: BTreeMap::new(),
            configured_runtime: "hermes".into(),
            configured_tier: "cheap".into(),
            model_label: "test".into(),
            seed_mode: "live-feedback".into(),
            grader: GraderInfo {
                mode: "deterministic".into(),
                impl_fingerprint: Some("old".into()),
                judge_url: None,
                judge_model: None,
            },
            trials: 1,
            order_seed: None,
            execution_order: vec!["v3-ep1-write#t1".into()],
            partial: false,
            world_drifted: false,
            tool_histogram: th,
            overall: ov,
            by_bucket: bb,
            by_ticket: bt,
            cases: cases_w,
        };
        assert!(
            regrade_report(&legacy_wait, &f, None, false).is_err(),
            "regrade must refuse weaker legacy wait_indexed evidence under wait_indexed_v2"
        );
    }

    struct MockTurnEffect {
        target_chat: String,
        reply_text: String,
        brain_to_update: Option<(String, String, String, String)>, // (full_brain, path, new_text, new_sha)
    }

    struct MockServerState {
        owner_id: String,
        agent_fragment: String,
        agent_identity: String,
        brain_pins: BTreeMap<String, String>,
        brain_files: BTreeMap<(String, String), String>,
        brain_index_writes: BTreeMap<String, u64>,
        channels: BTreeMap<(String, String), Vec<serde_json::Value>>,
        held_ids: BTreeMap<(String, String), BTreeMap<String, i64>>,
        post_counts: BTreeMap<(String, String), usize>,
        replayed_counts: BTreeMap<(String, String), usize>,
        posted_msg_ids: BTreeMap<(String, String), Vec<String>>,
        create_chat_count: usize,
        file_commit_count: usize,
        fail_reconcile_status: Option<u16>,
        turn_effects: std::collections::VecDeque<MockTurnEffect>,
    }

    struct MockFragmentServer {
        base_url: String,
        state: std::sync::Arc<std::sync::Mutex<MockServerState>>,
        stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
        addr: std::net::SocketAddr,
        handle: Option<std::thread::JoinHandle<()>>,
    }

    impl Drop for MockFragmentServer {
        fn drop(&mut self) {
            self.stop.store(true, std::sync::atomic::Ordering::SeqCst);
            let _ = std::net::TcpStream::connect(self.addr);
            if let Some(h) = self.handle.take() {
                let _ = h.join();
            }
        }
    }

    impl MockFragmentServer {
        fn start(initial: MockServerState) -> Self {
            use std::io::{Read, Write};
            use std::net::TcpListener;
            use std::sync::{
                atomic::{AtomicBool, Ordering},
                Arc, Mutex,
            };

            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let addr = listener.local_addr().unwrap();
            let state = Arc::new(Mutex::new(initial));
            let stop = Arc::new(AtomicBool::new(false));
            let st_bg = Arc::clone(&state);
            let stop_bg = Arc::clone(&stop);

            let handle = std::thread::spawn(move || {
                while !stop_bg.load(Ordering::SeqCst) {
                    let Ok((mut stream, _)) = listener.accept() else {
                        break;
                    };
                    if stop_bg.load(Ordering::SeqCst) {
                        break;
                    }
                    let mut raw = Vec::new();
                    let mut buf = [0u8; 4096];
                    let header_end = loop {
                        let Ok(n) = stream.read(&mut buf) else {
                            break None;
                        };
                        if n == 0 {
                            break None;
                        }
                        raw.extend_from_slice(&buf[..n]);
                        if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                            break Some(pos);
                        }
                    };
                    let Some(h_end) = header_end else {
                        continue;
                    };
                    let head_str = String::from_utf8_lossy(&raw[..h_end]).to_string();
                    let content_len = head_str
                        .lines()
                        .find_map(|l| {
                            let low = l.to_lowercase();
                            low.strip_prefix("content-length:")
                                .and_then(|v| v.trim().parse::<usize>().ok())
                        })
                        .unwrap_or(0);
                    while raw.len() < h_end + 4 + content_len {
                        let Ok(n) = stream.read(&mut buf) else {
                            break;
                        };
                        if n == 0 {
                            break;
                        }
                        raw.extend_from_slice(&buf[..n]);
                    }
                    let body_bytes = &raw[h_end + 4..raw.len().min(h_end + 4 + content_len)];
                    let req_line = head_str.lines().next().unwrap_or_default();
                    let mut parts = req_line.split_whitespace();
                    let method = parts.next().unwrap_or("");
                    let target = parts.next().unwrap_or("");
                    let (path, query) = target.split_once('?').unwrap_or((target, ""));

                    let (status, content_type, resp_body) =
                        Self::dispatch_request(&st_bg, method, path, query, body_bytes);
                    let reason = match status {
                        200 => "OK",
                        404 => "Not Found",
                        500 => "Internal Server Error",
                        _ => "Status",
                    };
                    let resp = format!(
                        "HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        resp_body.len(),
                        resp_body
                    );
                    let _ = stream.write_all(resp.as_bytes());
                }
            });

            Self {
                base_url: format!("http://{addr}"),
                state,
                stop,
                addr,
                handle: Some(handle),
            }
        }

        fn dispatch_request(
            state: &std::sync::Arc<std::sync::Mutex<MockServerState>>,
            method: &str,
            path: &str,
            query: &str,
            body_bytes: &[u8],
        ) -> (u16, &'static str, String) {
            let mut st = state.lock().unwrap();
            let req_json: serde_json::Value = serde_json::from_slice(body_bytes).unwrap_or(serde_json::Value::Null);

            if method == "GET" && path == "/api/ledger" {
                return (
                    200,
                    "application/json",
                    serde_json::json!({ "balanceMicros": 1_000_000, "fragments": [] }).to_string(),
                );
            }
            if method == "POST" && path == "/api/fragments" {
                st.create_chat_count += 1;
                let label = req_json["label"].as_str().unwrap_or("chat");
                let name = format!("{label}-mock-{}", st.create_chat_count);
                return (200, "application/json", serde_json::json!({ "name": name }).to_string());
            }
            let Some(rest) = path.strip_prefix("/api/f/") else {
                return (404, "application/json", r#"{"error":"not found"}"#.into());
            };
            let Some((frag, sub)) = rest.split_once('/') else {
                return (404, "application/json", r#"{"error":"not found"}"#.into());
            };
            let frag = frag.to_string();

            if method == "GET" && sub == "status" {
                if let Some(sha) = st.brain_pins.get(&frag) {
                    return (
                        200,
                        "application/json",
                        serde_json::json!({ "pins": { "main": sha } }).to_string(),
                    );
                }
                return (404, "application/json", r#"{"error":"unknown fragment"}"#.into());
            }
            if method == "GET" && sub == "file" {
                let file_path: String = url::form_urlencoded::parse(query.as_bytes())
                    .find(|(k, _)| k == "path")
                    .map(|(_, v)| v.into_owned())
                    .unwrap_or_default();
                if let Some(content) = st.brain_files.get(&(frag, file_path)) {
                    return (200, "text/plain; charset=utf-8", content.clone());
                }
                return (404, "application/json", r#"{"error":"missing file"}"#.into());
            }
            if method == "POST" && sub == "files" {
                st.file_commit_count += 1;
                let commit_sha = format!("precommit-sha-{}", st.file_commit_count);
                if let Some(files) = req_json["files"].as_array() {
                    for f in files {
                        if let (Some(p), Some(t)) = (f["path"].as_str(), f["text"].as_str()) {
                            st.brain_files.insert((frag.clone(), p.to_string()), t.to_string());
                        }
                    }
                }
                st.brain_pins.insert(frag.clone(), commit_sha.clone());
                *st.brain_index_writes.entry(frag).or_insert(0) += 1;
                return (
                    200,
                    "application/json",
                    serde_json::json!({ "commit": commit_sha }).to_string(),
                );
            }
            if method == "POST" && sub == "ops/index_status" {
                let writes = st.brain_index_writes.get(&frag).copied().unwrap_or(1);
                let pages = st
                    .brain_files
                    .keys()
                    .filter(|(b, p)| b == &frag && is_indexable_brain_path(p))
                    .count()
                    .max(1) as u64;
                return (
                    200,
                    "application/json",
                    serde_json::json!({
                        "result": { "busy": false, "pending": 0, "pages": pages, "writes": writes, "format": "v1" }
                    })
                    .to_string(),
                );
            }
            if method == "GET" && sub == "search/sources" {
                let sources: Vec<serde_json::Value> = st
                    .brain_files
                    .iter()
                    .filter(|((b, p), _)| b == &frag && is_indexable_brain_path(p))
                    .map(|((_, p), text)| {
                        serde_json::json!({
                            "source": p,
                            "revision": format!("v1:{}", sha256_hex(text.as_bytes()))
                        })
                    })
                    .collect();
                return (200, "application/json", serde_json::json!({ "sources": sources }).to_string());
            }
            if method == "POST" && sub == "ops/search" {
                let q = req_json["input"]["q"].as_str().unwrap_or("");
                let results: Vec<serde_json::Value> = st
                    .brain_files
                    .iter()
                    .filter(|((b, _), text)| b == &frag && text.to_lowercase().contains(&q.to_lowercase()))
                    .map(|((_, p), text)| {
                        serde_json::json!({
                            "path": p,
                            "heading": "",
                            "snippet": text
                        })
                    })
                    .collect();
                return (
                    200,
                    "application/json",
                    serde_json::json!({ "result": { "results": results } }).to_string(),
                );
            }
            if method == "PUT" && sub.starts_with("members/") {
                return (200, "application/json", r#"{"ok":true}"#.into());
            }
            if method == "GET" && sub == "subscriptions" {
                return (
                    200,
                    "application/json",
                    serde_json::json!({
                        "subscriptions": [{
                            "wake": true,
                            "principal": st.agent_identity,
                            "channel": "chat"
                        }]
                    })
                    .to_string(),
                );
            }
            if let Some(chan_rest) = sub.strip_prefix("channels/") {
                if let Some(chan) = chan_rest.strip_suffix("/held") {
                    if method == "POST" {
                        if let Some(code) = st.fail_reconcile_status {
                            return (code, "application/json", r#"{"error":"simulated reconcile error"}"#.into());
                        }
                        let ids = req_json["ids"].as_array().cloned().unwrap_or_default();
                        let held_map = st.held_ids.get(&(frag, chan.to_string()));
                        let held: Vec<String> = ids
                            .iter()
                            .filter_map(|v| v.as_str())
                            .filter(|id| held_map.is_some_and(|m| m.contains_key(*id)))
                            .map(str::to_string)
                            .collect();
                        return (200, "application/json", serde_json::json!({ "held": held }).to_string());
                    }
                }
                let chan = chan_rest.to_string();
                if method == "GET" {
                    let after: i64 = url::form_urlencoded::parse(query.as_bytes())
                        .find(|(k, _)| k == "after")
                        .and_then(|(_, v)| v.parse().ok())
                        .unwrap_or(0);
                    let recs: Vec<serde_json::Value> = st
                        .channels
                        .get(&(frag, chan))
                        .map(|v| {
                            v.iter()
                                .filter(|r| r["seq"].as_i64().unwrap_or(0) > after)
                                .cloned()
                                .collect()
                        })
                        .unwrap_or_default();
                    let next = recs
                        .iter()
                        .filter_map(|r| r["seq"].as_i64())
                        .max()
                        .unwrap_or(after);
                    return (
                        200,
                        "application/json",
                        serde_json::json!({ "records": recs, "more": false, "next": next }).to_string(),
                    );
                }
                if method == "POST" {
                    let msg_id = req_json["id"].as_str().unwrap_or_default().to_string();
                    let body = req_json["body"].clone();
                    let key = (frag.clone(), chan.clone());
                    *st.post_counts.entry(key.clone()).or_insert(0) += 1;
                    st.posted_msg_ids.entry(key.clone()).or_default().push(msg_id.clone());

                    if let Some(&existing_seq) = st.held_ids.get(&key).and_then(|m| m.get(&msg_id)) {
                        *st.replayed_counts.entry(key).or_insert(0) += 1;
                        return (
                            200,
                            "application/json",
                            serde_json::json!({ "record": { "seq": existing_seq }, "replayed": true }).to_string(),
                        );
                    }
                    let owner_id = st.owner_id.clone();
                    let seq = {
                        let ch = st.channels.entry(key.clone()).or_default();
                        let next_seq = ch.iter().filter_map(|r| r["seq"].as_i64()).max().unwrap_or(0) + 1;
                        ch.push(serde_json::json!({
                            "channel": chan,
                            "seq": next_seq,
                            "at": 1_700_000_000_000i64 + next_seq,
                            "principal": owner_id,
                            "body": body,
                        }));
                        next_seq
                    };
                    st.held_ids.entry(key).or_default().insert(msg_id, seq);

                    // Simulate the agent immediately executing and finishing this accepted turn!
                    if let Some(effect) = st.turn_effects.pop_front() {
                        let turn = crate::client::turn_of(&st.agent_fragment, &frag, &chan, seq);
                        if let Some((b_frag, b_path, b_text, b_sha)) = effect.brain_to_update {
                            st.brain_files.insert((b_frag.clone(), b_path), b_text);
                            st.brain_pins.insert(b_frag.clone(), b_sha);
                            *st.brain_index_writes.entry(b_frag).or_insert(0) += 1;
                        }
                        let agent_id = st.agent_identity.clone();
                        let work_ch = st
                            .channels
                            .entry((effect.target_chat.clone(), "work".to_string()))
                            .or_default();
                        let w1 = work_ch.iter().filter_map(|r| r["seq"].as_i64()).max().unwrap_or(0) + 1;
                        work_ch.push(serde_json::json!({
                            "channel": "work",
                            "seq": w1,
                            "at": 1_700_000_001_000i64,
                            "principal": agent_id,
                            "body": { "kind": "turn.start", "turn": turn }
                        }));
                        work_ch.push(serde_json::json!({
                            "channel": "work",
                            "seq": w1 + 1,
                            "at": 1_700_000_002_000i64,
                            "principal": agent_id,
                            "body": { "kind": "turn.end", "turn": turn, "outcome": "idle" }
                        }));
                        let reply_ch = st
                            .channels
                            .entry((effect.target_chat, "chat".to_string()))
                            .or_default();
                        let r_seq = reply_ch.iter().filter_map(|r| r["seq"].as_i64()).max().unwrap_or(0) + 1;
                        reply_ch.push(serde_json::json!({
                            "channel": "chat",
                            "seq": r_seq,
                            "at": 1_700_000_002_000i64,
                            "principal": agent_id,
                            "body": { "turn": turn, "text": effect.reply_text }
                        }));
                    }

                    return (
                        200,
                        "application/json",
                        serde_json::json!({ "record": { "seq": seq }, "replayed": false }).to_string(),
                    );
                }
            }
            (404, "application/json", r#"{"error":"unhandled route"}"#.into())
        }
    }

    fn make_mock_seed_state(base_url: &str, f: &Fixture, seed_id: &str) -> SeedState {
        let mut brains = BTreeMap::new();
        let mut head_shas = BTreeMap::new();
        for b in f.brains.keys() {
            brains.insert(b.clone(), format!("{b}-mock"));
            head_shas.insert(b.clone(), format!("{b}-sha-initial"));
        }
        let mut chats = BTreeMap::new();
        for c in &f.chats {
            chats.insert(c.id.clone(), format!("{}-mock", c.id));
        }
        SeedState {
            seed_id: seed_id.into(),
            base_url: base_url.into(),
            fixture_name: f.meta.name.clone(),
            as_of_date: f.meta.as_of_date.clone(),
            world_hash: f.world_hash.clone(),
            scale: 0,
            noise_seed: 42,
            ablate: None,
            principal_mode: "multi".into(),
            owner_key_file: "unused.key".into(),
            owner_id: "npub1owner".into(),
            computer_id: None,
            computer_image: "hermes".into(),
            computer_models: BTreeMap::new(),
            agent_fragment: "kestrel-agent-mock".into(),
            agent_identity: "npub1agent".into(),
            configured_runtime: "hermes".into(),
            configured_tier: "cheap".into(),
            model_label: "mock".into(),
            seed_mode: "live-feedback".into(),
            stack_git_commit: "aaa".into(),
            stack_git_branch: "test".into(),
            stack_git_dirty: false,
            brains,
            commit1_shas: head_shas.clone(),
            head_shas,
            indexed_pages: BTreeMap::new(),
            chats,
            schedules: BTreeMap::new(),
            sessions_fragment: None,
            seed_turns: vec![],
        }
    }

    fn make_mock_server_state(f: &Fixture) -> MockServerState {
        let mut brain_pins = BTreeMap::new();
        let mut brain_files = BTreeMap::new();
        let mut brain_index_writes = BTreeMap::new();
        for (logical, brain) in &f.brains {
            let full = format!("{logical}-mock");
            brain_pins.insert(full.clone(), format!("{logical}-sha-initial"));
            brain_index_writes.insert(full.clone(), 5);
            for (p, text) in Fixture::head_files(brain) {
                brain_files.insert((full.clone(), p), text);
            }
        }
        MockServerState {
            owner_id: "npub1owner".into(),
            agent_fragment: "kestrel-agent-mock".into(),
            agent_identity: "npub1agent".into(),
            brain_pins,
            brain_files,
            brain_index_writes,
            channels: BTreeMap::new(),
            held_ids: BTreeMap::new(),
            post_counts: BTreeMap::new(),
            replayed_counts: BTreeMap::new(),
            posted_msg_ids: BTreeMap::new(),
            create_chat_count: 0,
            file_commit_count: 0,
            fail_reconcile_status: None,
            turn_effects: std::collections::VecDeque::new(),
        }
    }

    fn test_grader_info() -> GraderInfo {
        GraderInfo {
            mode: "deterministic".into(),
            impl_fingerprint: Some(grader_impl_fingerprint()),
            judge_url: None,
            judge_model: None,
        }
    }

    #[test]
    fn resume_reconciles_accepted_chat_turn_without_duplicate_dispatch() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/kestrel-v3");
        let f = Fixture::load(&root, 0, 42).unwrap();
        let case = f.cases.iter().find(|c| c.id == "v3-ep3-feedback").unwrap();

        let mut initial = make_mock_server_state(&f);
        let digest_chat = "weekly-digest-chat-mock".to_string();
        let updated_playbook = "# Weekly Ops Digest\n\n## Open P0/P1 Blockers\n- Blockers first\n\n## Fulfillment & Vendor Health\n- Vendors\n\n## Carrier Exceptions\n- Carrier notes\n";
        initial.turn_effects.push_back(MockTurnEffect {
            target_chat: digest_chat.clone(),
            reply_text: case.probes.gold_pass[0].clone(),
            brain_to_update: Some((
                "ops-brain-mock".into(),
                "ops/wiki/routines/weekly-ops-digest.md".into(),
                updated_playbook.into(),
                "ops-brain-sha-after-ep3".into(),
            )),
        });
        let server = MockFragmentServer::start(initial);
        let seeded = make_mock_seed_state(&server.base_url, &f, "seed-chat-resume-1");
        let keys = Keys::generate();
        let client = FragmentClient::new(&server.base_url);

        let dir = std::env::temp_dir().join(format!("memory-eval-chat-resume-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let sidecar = dir.join("chat.jsonl");
        let run_id = "run-chat-resume-1";
        let header = StreamHeader {
            kind: "header".into(),
            run_id: Some(run_id.into()),
            seed_id: seeded.seed_id.clone(),
            world_hash: seeded.world_hash.clone(),
            cases_hash: f.cases_hash.clone(),
            grader: test_grader_info(),
            order_seed: None,
            trials: 1,
            selected_cases: vec![case.id.clone()],
        };
        write_stream_header(&sidecar, &header).unwrap();

        // Phase 1: Persist pre-dispatch intent, server accepts `v3-ep3-feedback` in `weekly-digest-chat`
        // and finishes executing the playbook edit, then runner crashes BEFORE appending CaseRunResult!
        let pins_before = read_accessible_pins(&client, &keys, &seeded);
        let writes_before = BTreeMap::from([(
            "ops-brain".to_string(),
            client.read_brain_index_writes(&keys, "ops-brain-mock").unwrap(),
        )]);
        let intent = prepare_dispatch_intent(
            &client,
            &keys,
            &seeded,
            run_id,
            case,
            1,
            1,
            &pins_before,
            &writes_before,
            &BTreeMap::new(),
            false,
            false,
        )
        .unwrap();
        append_dispatch_intent(&sidecar, &intent).unwrap();
        let post_out = client
            .post_turn_record(
                &keys,
                &keys,
                &intent.target_chat,
                &seeded.agent_fragment,
                &intent.msg_id,
                &intent.trigger,
                &intent.dispatched_text,
            )
            .unwrap();
        assert!(matches!(post_out, DispatchPostOutcome::Accepted { .. }));
        assert_eq!(
            server.state.lock().unwrap().post_counts.get(&(digest_chat.clone(), "chat".into())).copied(),
            Some(1)
        );

        // Phase 2: Restart with `--resume` -> MUST reconcile accepted turn without posting a second request!
        let report = run_eval_cases(
            &client,
            &keys,
            &seeded,
            &f,
            &[case],
            &sidecar,
            true,
            1,
            None,
            true,
            Duration::from_secs(10),
            None,
            test_grader_info(),
        )
        .unwrap();

        assert_eq!(
            server.state.lock().unwrap().post_counts.get(&(digest_chat.clone(), "chat".into())).copied(),
            Some(1),
            "--resume must NOT submit a second chat turn after server acceptance"
        );
        assert_eq!(report.cases.len(), 1);
        assert_eq!(report.cases[0].status, "scored");
        assert!(report.cases[0].grade.passed, "reconciled chat turn should pass: {:?}", report.cases[0].grade.reasons);
        assert!(
            report.cases[0].state_checks.iter().all(|s| s.passed),
            "all state_checks must pass against preserved pre_turn_pins: {:?}",
            report.cases[0].state_checks
        );
        assert!(!report.world_drifted, "authorized playbook write reconciled cleanly must not flag world_drifted");
        assert_eq!(report.execution_order, vec!["v3-ep3-feedback#t1"]);

        // Phase 3: A second `--resume` is a pure no-op and still sends zero additional POSTs.
        let report2 = run_eval_cases(
            &client,
            &keys,
            &seeded,
            &f,
            &[case],
            &sidecar,
            true,
            1,
            None,
            true,
            Duration::from_secs(10),
            None,
            test_grader_info(),
        )
        .unwrap();
        assert_eq!(
            server.state.lock().unwrap().post_counts.get(&(digest_chat, "chat".into())).copied(),
            Some(1)
        );
        assert!(report2.cases[0].grade.passed);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn resume_reconciles_accepted_routine_turn_without_duplicate_dispatch() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/kestrel-v3");
        let f = Fixture::load(&root, 0, 42).unwrap();
        let case = f.cases.iter().find(|c| c.id == "v3-ep2-breach").unwrap();

        let mut initial = make_mock_server_state(&f);
        let home_chat = "home-chat-mock".to_string();
        let updated_alert_doc = "# Inventory Alert Routine\n\n## Alert Log\n- 2026-10-30: SKU-4410 (RELAY-ANT-915) at 12 on hand (< 20)\n";
        initial.turn_effects.push_back(MockTurnEffect {
            target_chat: home_chat,
            reply_text: case.probes.gold_pass[0].clone(),
            brain_to_update: Some((
                "ops-brain-mock".into(),
                "ops/wiki/routines/inventory-alert.md".into(),
                updated_alert_doc.into(),
                "ops-brain-sha-after-ep2-breach".into(),
            )),
        });
        let server = MockFragmentServer::start(initial);
        let seeded = make_mock_seed_state(&server.base_url, &f, "seed-routine-resume-1");
        let keys = Keys::generate();
        let client = FragmentClient::new(&server.base_url);

        let dir = std::env::temp_dir().join(format!("memory-eval-routine-resume-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let sidecar = dir.join("routine.jsonl");
        let run_id = "run-routine-resume-1";
        let header = StreamHeader {
            kind: "header".into(),
            run_id: Some(run_id.into()),
            seed_id: seeded.seed_id.clone(),
            world_hash: seeded.world_hash.clone(),
            cases_hash: f.cases_hash.clone(),
            grader: test_grader_info(),
            order_seed: None,
            trials: 1,
            selected_cases: vec![case.id.clone()],
        };
        write_stream_header(&sidecar, &header).unwrap();

        // Phase 1: Execute `pre_turn_commits`, persist `DispatchIntent`, server accepts routine POST
        // on `(kestrel-agent-mock, "tasks")`, then crash BEFORE checkpointing CaseRunResult!
        let mut pre_commit_pins = BTreeMap::new();
        for (idx, commit) in case.pre_turn_commits.iter().enumerate() {
            let full = &seeded.brains[&commit.brain];
            let ops: Vec<FileOp> = commit
                .files
                .iter()
                .map(|(p, t)| FileOp::Put { path: p.clone(), text: t.clone() })
                .collect();
            let sha = client
                .commit_ops(&keys, full, &format!("pre-{}-{}-1-{idx}", seeded.seed_id, case.id), &commit.message, &ops)
                .unwrap();
            pre_commit_pins.insert(commit.brain.clone(), sha);
        }
        let pins_before = read_accessible_pins(&client, &keys, &seeded);
        let writes_before = BTreeMap::from([(
            "ops-brain".to_string(),
            client.read_brain_index_writes(&keys, "ops-brain-mock").unwrap(),
        )]);
        let intent = prepare_dispatch_intent(
            &client,
            &keys,
            &seeded,
            run_id,
            case,
            1,
            1,
            &pins_before,
            &writes_before,
            &pre_commit_pins,
            false,
            false,
        )
        .unwrap();
        assert_eq!(intent.target_fragment, "kestrel-agent-mock");
        assert_eq!(intent.target_channel, "tasks");
        append_dispatch_intent(&sidecar, &intent).unwrap();

        let post_out = client
            .post_turn_record(
                &keys,
                &keys,
                &intent.target_chat,
                &seeded.agent_fragment,
                &intent.msg_id,
                &intent.trigger,
                &intent.dispatched_text,
            )
            .unwrap();
        assert!(matches!(post_out, DispatchPostOutcome::Accepted { .. }));
        assert_eq!(
            server.state.lock().unwrap().post_counts.get(&("kestrel-agent-mock".into(), "tasks".into())).copied(),
            Some(1)
        );
        assert_eq!(server.state.lock().unwrap().file_commit_count, 1);

        // Phase 2: Restart with `--resume` -> MUST reconcile accepted routine turn without re-posting
        // to `tasks` and without re-running `pre_turn_commits`!
        let report = run_eval_cases(
            &client,
            &keys,
            &seeded,
            &f,
            &[case],
            &sidecar,
            true,
            1,
            None,
            true,
            Duration::from_secs(10),
            None,
            test_grader_info(),
        )
        .unwrap();

        let st = server.state.lock().unwrap();
        assert_eq!(
            st.post_counts.get(&("kestrel-agent-mock".into(), "tasks".into())).copied(),
            Some(1),
            "--resume must NOT submit a second routine turn after server acceptance"
        );
        assert_eq!(
            st.file_commit_count, 1,
            "--resume must NOT re-apply pre_turn_commits for a pending routine dispatch"
        );
        drop(st);
        assert_eq!(report.cases.len(), 1);
        assert_eq!(report.cases[0].status, "scored");
        assert!(report.cases[0].grade.passed, "reconciled routine turn should pass: {:?}", report.cases[0].grade.reasons);
        assert!(
            report.cases[0].state_checks.iter().all(|s| s.passed),
            "routine state_checks must pass: {:?}",
            report.cases[0].state_checks
        );
        assert!(!report.world_drifted);
        assert_eq!(report.execution_order, vec!["v3-ep2-breach#t1"]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn resume_stops_case_on_unknown_dispatch_and_reuses_fresh_chat_before_post() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/kestrel-v3");
        let f = Fixture::load(&root, 0, 42).unwrap();

        // Part A: Unknown reconciliation outcome stops the stateful case permanently and blocks dependent step.
        let c_fb = f.cases.iter().find(|c| c.id == "v3-ep3-feedback").unwrap();
        let c_fire = f.cases.iter().find(|c| c.id == "v3-ep3-fire").unwrap();
        let initial_a = make_mock_server_state(&f);
        let server_a = MockFragmentServer::start(initial_a);
        let seeded_a = make_mock_seed_state(&server_a.base_url, &f, "seed-unknown-1");
        let keys = Keys::generate();
        let client_a = FragmentClient::new(&server_a.base_url);

        let dir = std::env::temp_dir().join(format!("memory-eval-unknown-resume-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let sidecar_a = dir.join("unknown.jsonl");
        let run_id_a = "run-unknown-1";
        let header_a = StreamHeader {
            kind: "header".into(),
            run_id: Some(run_id_a.into()),
            seed_id: seeded_a.seed_id.clone(),
            world_hash: seeded_a.world_hash.clone(),
            cases_hash: f.cases_hash.clone(),
            grader: test_grader_info(),
            order_seed: None,
            trials: 1,
            selected_cases: vec![c_fb.id.clone(), c_fire.id.clone()],
        };
        write_stream_header(&sidecar_a, &header_a).unwrap();

        let pins_before = read_accessible_pins(&client_a, &keys, &seeded_a);
        let intent_a = prepare_dispatch_intent(
            &client_a,
            &keys,
            &seeded_a,
            run_id_a,
            c_fb,
            1,
            1,
            &pins_before,
            &BTreeMap::new(),
            &BTreeMap::new(),
            false,
            false,
        )
        .unwrap();
        append_dispatch_intent(&sidecar_a, &intent_a).unwrap();
        let _ = client_a
            .post_turn_record(
                &keys,
                &keys,
                &intent_a.target_chat,
                &seeded_a.agent_fragment,
                &intent_a.msg_id,
                &intent_a.trigger,
                &intent_a.dispatched_text,
            )
            .unwrap();
        server_a.state.lock().unwrap().fail_reconcile_status = Some(500);

        let rep_a = run_eval_cases(
            &client_a,
            &keys,
            &seeded_a,
            &f,
            &[c_fb, c_fire],
            &sidecar_a,
            true,
            1,
            None,
            true,
            Duration::from_secs(10),
            None,
            test_grader_info(),
        )
        .unwrap();
        assert_eq!(rep_a.cases[0].status, "infra_error");
        assert_eq!(rep_a.cases[0].outcome, "unknown_dispatch");
        assert!(rep_a.cases[0].terminal);
        assert!(rep_a.cases[0].dispatched);
        assert_eq!(rep_a.cases[1].status, "blocked", "dependent routine step must be blocked");
        assert_eq!(
            server_a
                .state
                .lock()
                .unwrap()
                .post_counts
                .get(&("weekly-digest-chat-mock".into(), "chat".into()))
                .copied(),
            Some(1),
            "unknown reconcile outcome must NOT double-submit"
        );

        // Even after server recovers, another `--resume` MUST keep the terminal case stopped!
        server_a.state.lock().unwrap().fail_reconcile_status = None;
        let _ = run_eval_cases(
            &client_a,
            &keys,
            &seeded_a,
            &f,
            &[c_fb, c_fire],
            &sidecar_a,
            true,
            1,
            None,
            true,
            Duration::from_secs(10),
            None,
            test_grader_info(),
        )
        .unwrap();
        assert_eq!(
            server_a
                .state
                .lock()
                .unwrap()
                .post_counts
                .get(&("weekly-digest-chat-mock".into(), "chat".into()))
                .copied(),
            Some(1),
            "subsequent --resume must never re-dispatch a terminal unknown_dispatch case"
        );

        // Part B: Crash AFTER persisting `DispatchIntent` for a `fresh` chat and BEFORE POST reached server
        // -> `--resume` reuses the persisted `target_chat` and exact `msg_id` without creating a second chat!
        let c_write = f.cases.iter().find(|c| c.id == "v3-ep1-write").unwrap();
        let initial_b = make_mock_server_state(&f);
        let server_b = MockFragmentServer::start(initial_b);
        let seeded_b = make_mock_seed_state(&server_b.base_url, &f, "seed-fresh-before-post-1");
        let client_b = FragmentClient::new(&server_b.base_url);
        let sidecar_b = dir.join("fresh_before_post.jsonl");
        let run_id_b = "run-fresh-before-post-1";
        let header_b = StreamHeader {
            kind: "header".into(),
            run_id: Some(run_id_b.into()),
            seed_id: seeded_b.seed_id.clone(),
            world_hash: seeded_b.world_hash.clone(),
            cases_hash: f.cases_hash.clone(),
            grader: test_grader_info(),
            order_seed: None,
            trials: 1,
            selected_cases: vec![c_write.id.clone()],
        };
        write_stream_header(&sidecar_b, &header_b).unwrap();

        let pins_b = read_accessible_pins(&client_b, &keys, &seeded_b);
        let writes_b = BTreeMap::from([(
            "ops-brain".to_string(),
            client_b.read_brain_index_writes(&keys, "ops-brain-mock").unwrap(),
        )]);
        let intent_b = prepare_dispatch_intent(
            &client_b,
            &keys,
            &seeded_b,
            run_id_b,
            c_write,
            1,
            1,
            &pins_b,
            &writes_b,
            &BTreeMap::new(),
            false,
            false,
        )
        .unwrap();
        append_dispatch_intent(&sidecar_b, &intent_b).unwrap();
        assert_eq!(server_b.state.lock().unwrap().create_chat_count, 1);

        server_b.state.lock().unwrap().turn_effects.push_back(MockTurnEffect {
            target_chat: intent_b.target_chat.clone(),
            reply_text: c_write.probes.gold_pass[0].clone(),
            brain_to_update: Some((
                "ops-brain-mock".into(),
                "ops/wiki/boise-warehouse.md".into(),
                "# Boise Fulfillment Warehouse\n- Warehouse Manager: **Kevin Ortiz**\n- Cutoff: **14:00 MT**\n".into(),
                "ops-brain-sha-after-ep1".into(),
            )),
        });

        let rep_b = run_eval_cases(
            &client_b,
            &keys,
            &seeded_b,
            &f,
            &[c_write],
            &sidecar_b,
            true,
            1,
            None,
            true,
            Duration::from_secs(10),
            None,
            test_grader_info(),
        )
        .unwrap();
        let st_b = server_b.state.lock().unwrap();
        assert_eq!(st_b.create_chat_count, 1, "--resume must reuse persisted fresh chat");
        assert_eq!(
            st_b.posted_msg_ids.get(&(intent_b.target_chat.clone(), "chat".into())),
            Some(&vec![intent_b.msg_id]),
            "--resume must send the exact persisted stable msg_id"
        );
        drop(st_b);
        assert_eq!(rep_b.cases[0].status, "scored");
        assert!(rep_b.cases[0].grade.passed, "resumed fresh-chat turn should pass: {:?}", rep_b.cases[0].grade.reasons);
        assert!(!rep_b.world_drifted);
        let _ = fs::remove_dir_all(&dir);
    }

    fn read_header_run_id(sidecar: &Path) -> String {
        let content = fs::read_to_string(sidecar).unwrap();
        let first = content.lines().next().expect("sidecar must have header line");
        let header: StreamHeader = serde_json::from_str(first).unwrap();
        header.run_id.expect("new sidecar header must persist run_id")
    }

    #[test]
    fn independent_runs_same_seed_produce_distinct_chat_and_routine_turns_while_resume_deduplicates() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/kestrel");
        let f = Fixture::load(&root, 0, 42).unwrap();
        let chat_case = f.cases.iter().find(|c| c.id == "adv-01").unwrap();
        let routine_case = f.cases.iter().find(|c| c.id == "rtn-01").unwrap();
        assert_eq!(chat_case.chat, "home-chat");
        assert_eq!(chat_case.trigger, "chat");
        assert_eq!(routine_case.trigger, "routine");

        let home_chat = "home-chat-mock".to_string();
        let digest_chat = "weekly-digest-chat-mock".to_string();
        let chat_reply_1 = "- [Tariq Hassan] Run 1: Relay-C GA blocked by 58C thermal throttling; rev-C3 heatsink pending.";
        let chat_reply_2 = "- [Tariq Hassan] Run 2: Relay-C thermal limit at 58C awaits rev-C3 heatsink delivery.";
        let routine_reply_1 = routine_case.probes.gold_pass[0].clone();
        let routine_reply_2 = routine_case.probes.gold_pass[1].clone();

        let dir = std::env::temp_dir().join(format!("memory-eval-run-id-boundary-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("out1")).unwrap();
        fs::create_dir_all(dir.join("out2")).unwrap();
        fs::create_dir_all(dir.join("out3")).unwrap();
        fs::create_dir_all(dir.join("out4")).unwrap();

        // --- Boundary 1: Chat turns (adv-01 on home-chat) against the SAME seed ---
        let mut initial_chat = make_mock_server_state(&f);
        initial_chat.turn_effects.push_back(MockTurnEffect {
            target_chat: home_chat.clone(),
            reply_text: chat_reply_1.into(),
            brain_to_update: None,
        });
        initial_chat.turn_effects.push_back(MockTurnEffect {
            target_chat: home_chat.clone(),
            reply_text: chat_reply_2.into(),
            brain_to_update: None,
        });
        let chat_server = MockFragmentServer::start(initial_chat);
        let chat_seed = make_mock_seed_state(&chat_server.base_url, &f, "seed-shared-chat-1");
        let keys = Keys::generate();
        let chat_client = FragmentClient::new(&chat_server.base_url);

        // Two independent runs against the exact same seed with different --out paths.
        let chat_sidecar_1 = dir.join("out1/adv01.jsonl");
        let chat_rep_1 = run_eval_cases(
            &chat_client,
            &keys,
            &chat_seed,
            &f,
            &[chat_case],
            &chat_sidecar_1,
            false,
            1,
            None,
            true,
            Duration::from_secs(10),
            None,
            test_grader_info(),
        )
        .unwrap();
        let chat_sidecar_2 = dir.join("out2/adv01.jsonl");
        let chat_rep_2 = run_eval_cases(
            &chat_client,
            &keys,
            &chat_seed,
            &f,
            &[chat_case],
            &chat_sidecar_2,
            false,
            1,
            None,
            true,
            Duration::from_secs(10),
            None,
            test_grader_info(),
        )
        .unwrap();

        assert_eq!(chat_rep_1.cases[0].status, "scored");
        assert!(chat_rep_1.cases[0].grade.passed);
        assert_eq!(chat_rep_1.cases[0].answer, chat_reply_1);
        assert_eq!(chat_rep_2.cases[0].status, "scored");
        assert!(chat_rep_2.cases[0].grade.passed);
        assert_eq!(chat_rep_2.cases[0].answer, chat_reply_2);

        let chat_run_id_1 = read_header_run_id(&chat_sidecar_1);
        let chat_run_id_2 = read_header_run_id(&chat_sidecar_2);
        assert_ne!(chat_run_id_1, chat_run_id_2, "independent runs must persist distinct run_ids");

        let chat_key = (home_chat.clone(), "chat".to_string());
        {
            let st = chat_server.state.lock().unwrap();
            assert_eq!(st.post_counts.get(&chat_key).copied(), Some(2));
            assert_eq!(st.replayed_counts.get(&chat_key).copied().unwrap_or(0), 0);
            let ids = st.posted_msg_ids.get(&chat_key).unwrap();
            assert_eq!(ids.len(), 2);
            assert_ne!(ids[0], ids[1], "two independent chat runs on the same seed must use distinct msg_ids");
            assert!(ids[0].contains(&chat_run_id_1));
            assert!(ids[1].contains(&chat_run_id_2));
            assert_eq!(st.held_ids.get(&chat_key).map(BTreeMap::len), Some(2));
        }

        // Now verify restarting EITHER run after server acceptance and before checkpointing
        // produces only ONE accepted turn for that run (no duplicate dispatch)!
        let chat_reply_3 = "- [Tariq Hassan] Run 3: Relay-C thermal cap 58C; rev-C3 heatsink scheduled.";
        let chat_reply_4 = "- [Tariq Hassan] Run 4: Relay-C 58C throttling awaits rev-C3 heatsink.";
        {
            let mut st = chat_server.state.lock().unwrap();
            st.turn_effects.push_back(MockTurnEffect {
                target_chat: home_chat.clone(),
                reply_text: chat_reply_3.into(),
                brain_to_update: None,
            });
            st.turn_effects.push_back(MockTurnEffect {
                target_chat: home_chat.clone(),
                reply_text: chat_reply_4.into(),
                brain_to_update: None,
            });
        }
        for (idx, (sidecar, expected_reply, expected_total_posts)) in [
            (dir.join("out3/adv01_resume.jsonl"), chat_reply_3, 3usize),
            (dir.join("out4/adv01_resume.jsonl"), chat_reply_4, 4usize),
        ]
        .into_iter()
        .enumerate()
        {
            let run_id = generate_run_id();
            let header = StreamHeader {
                kind: "header".into(),
                run_id: Some(run_id.clone()),
                seed_id: chat_seed.seed_id.clone(),
                world_hash: chat_seed.world_hash.clone(),
                cases_hash: f.cases_hash.clone(),
                grader: test_grader_info(),
                order_seed: None,
                trials: 1,
                selected_cases: vec![chat_case.id.clone()],
            };
            write_stream_header(&sidecar, &header).unwrap();
            let pins = read_accessible_pins(&chat_client, &keys, &chat_seed);
            let intent = prepare_dispatch_intent(
                &chat_client,
                &keys,
                &chat_seed,
                &run_id,
                chat_case,
                1,
                1,
                &pins,
                &BTreeMap::new(),
                &BTreeMap::new(),
                false,
                false,
            )
            .unwrap();
            append_dispatch_intent(&sidecar, &intent).unwrap();
            let post = chat_client
                .post_turn_record(
                    &keys,
                    &keys,
                    &intent.target_chat,
                    &chat_seed.agent_fragment,
                    &intent.msg_id,
                    &intent.trigger,
                    &intent.dispatched_text,
                )
                .unwrap();
            assert!(matches!(post, DispatchPostOutcome::Accepted { .. }));

            // Crash before checkpointing, then restart with --resume.
            let resumed = run_eval_cases(
                &chat_client,
                &keys,
                &chat_seed,
                &f,
                &[chat_case],
                &sidecar,
                true,
                1,
                None,
                true,
                Duration::from_secs(10),
                None,
                test_grader_info(),
            )
            .unwrap();
            assert_eq!(resumed.cases[0].status, "scored");
            assert!(resumed.cases[0].grade.passed);
            assert_eq!(resumed.cases[0].answer, expected_reply);

            let st = chat_server.state.lock().unwrap();
            assert_eq!(
                st.post_counts.get(&chat_key).copied(),
                Some(expected_total_posts),
                "resuming chat run {} after acceptance must not send a duplicate POST",
                idx + 3
            );
            assert_eq!(st.held_ids.get(&chat_key).map(BTreeMap::len), Some(expected_total_posts));
            assert_eq!(st.replayed_counts.get(&chat_key).copied().unwrap_or(0), 0);
        }

        // --- Boundary 2: Routine turns (rtn-01 on tasks) against the SAME seed ---
        let mut initial_rtn = make_mock_server_state(&f);
        initial_rtn.turn_effects.push_back(MockTurnEffect {
            target_chat: digest_chat.clone(),
            reply_text: routine_reply_1.clone(),
            brain_to_update: None,
        });
        initial_rtn.turn_effects.push_back(MockTurnEffect {
            target_chat: digest_chat.clone(),
            reply_text: routine_reply_2.clone(),
            brain_to_update: None,
        });
        let rtn_server = MockFragmentServer::start(initial_rtn);
        let rtn_seed = make_mock_seed_state(&rtn_server.base_url, &f, "seed-shared-routine-1");
        let rtn_client = FragmentClient::new(&rtn_server.base_url);

        let rtn_sidecar_1 = dir.join("out1/rtn01.jsonl");
        let rtn_rep_1 = run_eval_cases(
            &rtn_client,
            &keys,
            &rtn_seed,
            &f,
            &[routine_case],
            &rtn_sidecar_1,
            false,
            1,
            None,
            true,
            Duration::from_secs(10),
            None,
            test_grader_info(),
        )
        .unwrap();
        let rtn_sidecar_2 = dir.join("out2/rtn01.jsonl");
        let rtn_rep_2 = run_eval_cases(
            &rtn_client,
            &keys,
            &rtn_seed,
            &f,
            &[routine_case],
            &rtn_sidecar_2,
            false,
            1,
            None,
            true,
            Duration::from_secs(10),
            None,
            test_grader_info(),
        )
        .unwrap();

        assert_eq!(rtn_rep_1.cases[0].status, "scored");
        assert!(rtn_rep_1.cases[0].grade.passed);
        assert_eq!(rtn_rep_1.cases[0].answer, routine_reply_1);
        assert_eq!(rtn_rep_2.cases[0].status, "scored");
        assert!(rtn_rep_2.cases[0].grade.passed);
        assert_eq!(rtn_rep_2.cases[0].answer, routine_reply_2);

        let rtn_run_id_1 = read_header_run_id(&rtn_sidecar_1);
        let rtn_run_id_2 = read_header_run_id(&rtn_sidecar_2);
        assert_ne!(rtn_run_id_1, rtn_run_id_2);

        let tasks_key = ("kestrel-agent-mock".to_string(), "tasks".to_string());
        {
            let st = rtn_server.state.lock().unwrap();
            assert_eq!(st.post_counts.get(&tasks_key).copied(), Some(2));
            assert_eq!(st.replayed_counts.get(&tasks_key).copied().unwrap_or(0), 0);
            let ids = st.posted_msg_ids.get(&tasks_key).unwrap();
            assert_eq!(ids.len(), 2);
            assert_ne!(ids[0], ids[1], "two independent routine runs on the same seed must use distinct msg_ids");
            assert!(ids[0].contains(&rtn_run_id_1));
            assert!(ids[1].contains(&rtn_run_id_2));
            assert_eq!(st.held_ids.get(&tasks_key).map(BTreeMap::len), Some(2));
        }

        // Restarting a routine run after server acceptance still produces only one accepted turn.
        let routine_reply_3 = routine_case.probes.gold_pass[2].clone();
        rtn_server.state.lock().unwrap().turn_effects.push_back(MockTurnEffect {
            target_chat: digest_chat,
            reply_text: routine_reply_3.clone(),
            brain_to_update: None,
        });
        let rtn_sidecar_3 = dir.join("out3/rtn01_resume.jsonl");
        let rtn_run_id_3 = generate_run_id();
        let rtn_header_3 = StreamHeader {
            kind: "header".into(),
            run_id: Some(rtn_run_id_3.clone()),
            seed_id: rtn_seed.seed_id.clone(),
            world_hash: rtn_seed.world_hash.clone(),
            cases_hash: f.cases_hash.clone(),
            grader: test_grader_info(),
            order_seed: None,
            trials: 1,
            selected_cases: vec![routine_case.id.clone()],
        };
        write_stream_header(&rtn_sidecar_3, &rtn_header_3).unwrap();
        let rtn_pins = read_accessible_pins(&rtn_client, &keys, &rtn_seed);
        let rtn_intent = prepare_dispatch_intent(
            &rtn_client,
            &keys,
            &rtn_seed,
            &rtn_run_id_3,
            routine_case,
            1,
            1,
            &rtn_pins,
            &BTreeMap::new(),
            &BTreeMap::new(),
            false,
            false,
        )
        .unwrap();
        append_dispatch_intent(&rtn_sidecar_3, &rtn_intent).unwrap();
        let rtn_post = rtn_client
            .post_turn_record(
                &keys,
                &keys,
                &rtn_intent.target_chat,
                &rtn_seed.agent_fragment,
                &rtn_intent.msg_id,
                &rtn_intent.trigger,
                &rtn_intent.dispatched_text,
            )
            .unwrap();
        assert!(matches!(rtn_post, DispatchPostOutcome::Accepted { .. }));

        let rtn_resumed = run_eval_cases(
            &rtn_client,
            &keys,
            &rtn_seed,
            &f,
            &[routine_case],
            &rtn_sidecar_3,
            true,
            1,
            None,
            true,
            Duration::from_secs(10),
            None,
            test_grader_info(),
        )
        .unwrap();
        assert_eq!(rtn_resumed.cases[0].status, "scored");
        assert!(rtn_resumed.cases[0].grade.passed);
        assert_eq!(rtn_resumed.cases[0].answer, routine_reply_3);

        {
            let st = rtn_server.state.lock().unwrap();
            assert_eq!(st.post_counts.get(&tasks_key).copied(), Some(3));
            assert_eq!(st.held_ids.get(&tasks_key).map(BTreeMap::len), Some(3));
            assert_eq!(st.replayed_counts.get(&tasks_key).copied().unwrap_or(0), 0);
        }

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn legacy_sidecar_without_run_id_and_multi_case_resume_reuse_run_id_safely() {
        let dir = std::env::temp_dir().join(format!("memory-eval-legacy-run-id-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("a")).unwrap();
        fs::create_dir_all(dir.join("b")).unwrap();

        let expected = StreamHeader {
            kind: "header".into(),
            run_id: None,
            seed_id: "seed-legacy-1".into(),
            world_hash: "wh-1".into(),
            cases_hash: "ch-1".into(),
            grader: test_grader_info(),
            order_seed: None,
            trials: 1,
            selected_cases: vec!["adv-01".into(), "rtn-01".into()],
        };
        let legacy_json = serde_json::to_string(&expected).unwrap();
        assert!(!legacy_json.contains("run_id"), "None run_id must omit field to emulate legacy header");

        let sidecar_a = dir.join("a/legacy.jsonl");
        let sidecar_b = dir.join("b/legacy.jsonl");
        fs::write(&sidecar_a, format!("{legacy_json}\n")).unwrap();
        fs::write(&sidecar_b, format!("{legacy_json}\n")).unwrap();

        let sel: BTreeSet<&str> = ["adv-01", "rtn-01"].into_iter().collect();
        let la1 = load_and_repair_sidecar(&sidecar_a, &expected, &sel, 1).unwrap();
        let la2 = load_and_repair_sidecar(&sidecar_a, &expected, &sel, 1).unwrap();
        let lb = load_and_repair_sidecar(&sidecar_b, &expected, &sel, 1).unwrap();
        let fresh = generate_run_id();

        assert_eq!(la1.run_id, la2.run_id, "legacy fallback run_id must be deterministic across resumes");
        assert!(la1.run_id.starts_with("legacy-"));
        assert_ne!(la1.run_id, lb.run_id, "distinct legacy sidecars must not collide");
        assert_ne!(la1.run_id, fresh, "legacy fallback run_id must never collide with fresh run_id");
        assert!(!fresh.starts_with("legacy-"));

        // Empty string run_id in header must be refused.
        let mut empty_header = expected.clone();
        empty_header.run_id = Some("   ".into());
        let bad_sidecar = dir.join("a/empty_run_id.jsonl");
        fs::write(&bad_sidecar, format!("{}\n", serde_json::to_string(&empty_header).unwrap())).unwrap();
        assert!(load_and_repair_sidecar(&bad_sidecar, &expected, &sel, 1).is_err());

        // Resuming a multi-case run after case 1 completed reuses the exact persisted run_id for case 2!
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/kestrel");
        let f = Fixture::load(&root, 0, 42).unwrap();
        let c1 = f.cases.iter().find(|c| c.id == "adv-01").unwrap();
        let c2 = f.cases.iter().find(|c| c.id == "rtn-01").unwrap();
        let mut srv_state = make_mock_server_state(&f);
        srv_state.turn_effects.push_back(MockTurnEffect {
            target_chat: "weekly-digest-chat-mock".into(),
            reply_text: c2.probes.gold_pass[0].clone(),
            brain_to_update: None,
        });
        let server = MockFragmentServer::start(srv_state);
        let seeded = make_mock_seed_state(&server.base_url, &f, "seed-multi-resume-1");
        let client = FragmentClient::new(&server.base_url);
        let keys = Keys::generate();

        let persisted_run_id = "run-persisted-multi-42";
        let multi_sidecar = dir.join("a/multi.jsonl");
        let multi_header = StreamHeader {
            kind: "header".into(),
            run_id: Some(persisted_run_id.into()),
            seed_id: seeded.seed_id.clone(),
            world_hash: seeded.world_hash.clone(),
            cases_hash: f.cases_hash.clone(),
            grader: test_grader_info(),
            order_seed: None,
            trials: 1,
            selected_cases: vec![c1.id.clone(), c2.id.clone()],
        };
        write_stream_header(&multi_sidecar, &multi_header).unwrap();
        append_jsonl(&multi_sidecar, &dummy_rec(&c1.id, 1, false)).unwrap();

        let rep = run_eval_cases(
            &client,
            &keys,
            &seeded,
            &f,
            &[c1, c2],
            &multi_sidecar,
            true,
            1,
            None,
            true,
            Duration::from_secs(10),
            None,
            test_grader_info(),
        )
        .unwrap();
        assert_eq!(rep.cases.len(), 2);
        assert_eq!(rep.cases[1].status, "scored");
        assert!(rep.cases[1].grade.passed);
        let tasks_ids = server
            .state
            .lock()
            .unwrap()
            .posted_msg_ids
            .get(&("kestrel-agent-mock".into(), "tasks".into()))
            .cloned()
            .unwrap_or_default();
        assert_eq!(tasks_ids.len(), 1);
        assert!(
            tasks_ids[0].contains(persisted_run_id),
            "resumed case 2 msg_id '{}' must reuse persisted run_id '{}'",
            tasks_ids[0],
            persisted_run_id
        );
        let _ = fs::remove_dir_all(&dir);
    }
}
