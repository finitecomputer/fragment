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
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{bail, ensure, Context, Result};
use clap::{Parser, Subcommand};
use fragment_nip98::Keys;

use crate::client::{seed_fixture, FragmentClient, SeedOptions, SeedState};
use crate::fixture::{EvalCase, Fixture};
use crate::grade::{grade_case, grader_impl_fingerprint, GradeResult, JudgeConfig};
use crate::report::{compare_reports, CaseRunResult, DriftMarker, EvalReport, GitVersion, GraderInfo, StreamHeader};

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
        /// Optional ablation to verify case provenance (`chats`, `commit2`, `meta`).
        #[arg(long, value_parser = ["chats", "commit2", "meta"])]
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
            let mut selected: Vec<&EvalCase> = f
                .cases
                .iter()
                .filter(|c| bucket.as_ref().is_none_or(|b| c.bucket == *b))
                .filter(|c| only_set.as_ref().is_none_or(|ids| ids.contains(&c.id)))
                .collect();
            ensure!(!selected.is_empty(), "case filter matched 0 cases");
            let selected_ids: BTreeSet<&str> = selected.iter().map(|c| c.id.as_str()).collect();

            if let Some(seed) = order_seed {
                shuffle_deterministic(&mut selected, seed);
            }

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
            if let Some(parent) = stream_path.parent() {
                if !parent.as_os_str().is_empty() {
                    fs::create_dir_all(parent)?;
                }
            }

            let selected_case_order: Vec<String> = selected.iter().map(|c| c.id.clone()).collect();
            let expected_header = StreamHeader {
                kind: "header".into(),
                seed_id: seeded.seed_id.clone(),
                world_hash: seeded.world_hash.clone(),
                cases_hash: f.cases_hash.clone(),
                grader: grader_info.clone(),
                order_seed,
                trials,
                selected_cases: selected_case_order,
            };
            let (mut prior_by_key, prior_world_drifted) = if resume && stream_path.exists() {
                let (loaded, drifted) = load_and_repair_sidecar(&stream_path, &expected_header, &selected_ids, trials)?;
                println!("Resumed {} verified completed rows from {}", loaded.len(), stream_path.display());
                (loaded, drifted)
            } else {
                fs::write(&stream_path, format!("{}\n", serde_json::to_string(&expected_header)?))?;
                (BTreeMap::new(), false)
            };

            // If a judge is configured, retry grading any resumed rows that fell back due to a transient judge error
            // (re-grading the stored answer without re-running the agent turn!).
            if let Some(ref judge_cfg) = judge {
                let case_by_id: BTreeMap<&str, &EvalCase> =
                    selected.iter().map(|c| (c.id.as_str(), *c)).collect();
                let retry_keys: Vec<(String, usize)> = prior_by_key
                    .iter()
                    .filter(|(_, r)| r.status == "scored" && r.grade.judge_error.is_some())
                    .map(|(k, _)| k.clone())
                    .collect();
                for key in retry_keys {
                    if let (Some(case), Some(mut rec)) = (case_by_id.get(key.0.as_str()), prior_by_key.get(&key).cloned()) {
                        let new_grade = grade_case(case, &rec.answer, rec.visible_reply_count, Some(judge_cfg))?;
                        if new_grade.judge_error.is_none() {
                            println!("  Re-graded {} (t{}) with restored judge -> {}", rec.id, rec.trial, if new_grade.passed { "PASS" } else { "FAIL" });
                            rec.grade = new_grade;
                            append_jsonl(&stream_path, &rec)?;
                            prior_by_key.insert(key, rec);
                        }
                    }
                }
            }

            let expected_pins = expected_accessible_pins(&seeded);
            let pins_before = read_accessible_pins(&client, &keys, &seeded);
            let mut drift_marker_written = prior_world_drifted;
            if pins_before != expected_pins && !drift_marker_written {
                append_drift_marker(&stream_path)?;
                drift_marker_written = true;
            }
            let timeout = Duration::from_secs(timeout_secs);
            let run_tag = now_epoch_s();

            for trial in 1..=trials {
                for case in &selected {
                    if prior_by_key.contains_key(&(case.id.clone(), trial)) {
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
                        append_jsonl(&stream_path, &rec)?;
                        prior_by_key.insert((rec.id.clone(), rec.trial), rec);
                        continue;
                    }

                    print!("Running {:<7} (t{trial}) [{:<10}] ... ", case.id, case.bucket);
                    let turn_pins_before = read_accessible_pins(&client, &keys, &seeded);
                    if turn_pins_before != expected_pins && !drift_marker_written {
                        append_drift_marker(&stream_path)?;
                        drift_marker_written = true;
                    }
                    let res = execute_one_case(
                        &client,
                        &keys,
                        &seeded,
                        case,
                        trial,
                        run_tag,
                        timeout,
                        judge.as_ref(),
                    );
                    let turn_pins_after = read_accessible_pins(&client, &keys, &seeded);
                    let drifted_at_turn = turn_pins_before != expected_pins || turn_pins_after != expected_pins;
                    let mut rec = match res {
                        Ok(r) => r,
                        Err(e) => CaseRunResult {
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
                            wall_latency_ms: 0,
                            turn_latency_ms: None,
                            cost_micros: None,
                            agent_cost_micros: None,
                            outcome: "error".into(),
                            infra_error: Some(format!("{e:#}")),
                            world_drifted_at_turn: drifted_at_turn,
                        },
                    };
                    rec.world_drifted_at_turn = drifted_at_turn;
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
                    append_jsonl(&stream_path, &rec)?;
                    prior_by_key.insert((rec.id.clone(), rec.trial), rec);
                }
            }

            let results: Vec<CaseRunResult> = prior_by_key.into_values().collect();
            let pins_after = read_accessible_pins(&client, &keys, &seeded);
            let world_drifted = prior_world_drifted
                || compute_world_drifted(&pins_before, &pins_after, &expected_pins, &results);
            if world_drifted && !drift_marker_written {
                append_drift_marker(&stream_path)?;
            }

            let (overall, by_bucket, by_ticket, tool_histogram) = EvalReport::summarize(&results);
            let report = EvalReport {
                schema_version: 3,
                timestamp_utc: format!("{run_tag}"),
                seed_id: seeded.seed_id,
                harness_version: GitVersion::detect(Path::new(env!("CARGO_MANIFEST_DIR"))),
                stack_version: GitVersion {
                    git_commit: seeded.stack_git_commit,
                    git_branch: seeded.stack_git_branch,
                    git_dirty: seeded.stack_git_dirty,
                },
                fixture_name: f.meta.name,
                as_of_date: f.meta.as_of_date,
                world_hash: f.world_hash,
                cases_hash: f.cases_hash,
                scale: seeded.scale,
                noise_seed: seeded.noise_seed,
                ablate: seeded.ablate,
                principal_mode: seeded.principal_mode,
                target_url: seeded.base_url,
                computer_image: seeded.computer_image,
                computer_models: seeded.computer_models,
                configured_runtime: seeded.configured_runtime,
                configured_tier: seeded.configured_tier,
                model_label: seeded.model_label,
                seed_mode: seeded.seed_mode,
                grader: grader_info,
                trials,
                order_seed,
                partial,
                world_drifted,
                tool_histogram,
                overall,
                by_bucket,
                by_ticket,
                cases: results,
            };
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
    }
}

#[allow(clippy::too_many_arguments)]
fn execute_one_case(
    client: &FragmentClient,
    keys: &Keys,
    seeded: &SeedState,
    case: &EvalCase,
    trial: usize,
    run_tag: u64,
    timeout: Duration,
    judge: Option<&JudgeConfig>,
) -> Result<CaseRunResult> {
    let target_chat = if case.chat == "fresh" {
        let c = client.create_chat(
            keys,
            &format!("eval-{}-t{trial}", case.id),
            &format!("Eval {} (t{trial})", case.id),
        )?;
        client.add_own_agent(keys, &c, &seeded.agent_identity, "editor")?;
        client.wait_chat_subscribed(keys, &c, &seeded.agent_identity, Duration::from_secs(30))?;
        c
    } else {
        seeded
            .chats
            .get(&case.chat)
            .with_context(|| format!("seeded state missing chat {}", case.chat))?
            .clone()
    };

    let text = if case.trigger == "routine" {
        case.routine_text.as_deref().unwrap_or(&case.prompt)
    } else {
        &case.prompt
    };

    let turn = client.run_turn_and_wait(
        keys,
        keys,
        &target_chat,
        &seeded.agent_fragment,
        &seeded.agent_identity,
        &format!("eval-{}-t{trial}-{run_tag}", case.id),
        &case.trigger,
        text,
        timeout,
    )?;

    let (status, grade) = match turn.outcome.as_str() {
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
        ),
        _ => ("scored".to_string(), grade_case(case, &turn.answer, turn.visible_reply_count, judge)?),
    };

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
        wall_latency_ms: turn.wall_latency_ms,
        turn_latency_ms: turn.turn_latency_ms,
        cost_micros: turn.cost_micros,
        agent_cost_micros: turn.agent_cost_micros,
        outcome: turn.outcome,
        infra_error: None,
        world_drifted_at_turn: false,
    })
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
        wall_latency_ms: 0,
        turn_latency_ms: None,
        cost_micros: None,
        agent_cost_micros: None,
        outcome: "n/a".into(),
        infra_error: None,
        world_drifted_at_turn: false,
    }
}

/// Loads an existing `<out>.jsonl` sidecar under `--resume`, verifying full provenance
/// (`seed_id`, `world_hash`, `cases_hash`, `grader` including `judge_url`, `order_seed`,
/// `trials`, and exact ordered `selected_cases`), preserving persisted `DriftMarker` lines,
/// AND repairing any byte/UTF-8 truncated trailing line before future appends.
fn load_and_repair_sidecar(
    stream_path: &Path,
    expected: &StreamHeader,
    selected_ids: &BTreeSet<&str>,
    trials: usize,
) -> Result<(BTreeMap<(String, usize), CaseRunResult>, bool)> {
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

    let mut prior_by_key: BTreeMap<(String, usize), CaseRunResult> = BTreeMap::new();
    let mut prior_world_drifted = false;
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
                prior_world_drifted |= marker.world_drifted;
                valid_lines.push(line.to_string());
                continue;
            }
        }
        match serde_json::from_str::<CaseRunResult>(line) {
            Ok(rec) => {
                valid_lines.push(line.to_string());
                // Preserve observed world drift from EVERY valid in-scope attempt (including
                // retried `timeout` / `infra_error` rows) before filtering for terminal reuse!
                if selected_ids.contains(rec.id.as_str()) && rec.trial <= trials {
                    prior_world_drifted |= rec.world_drifted_at_turn;
                    if rec.status == "scored" || rec.status == "not_applicable" {
                        prior_by_key.insert((rec.id.clone(), rec.trial), rec);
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
        fs::write(stream_path, repaired)?;
    }
    Ok((prior_by_key, prior_world_drifted))
}

fn append_drift_marker(path: &Path) -> Result<()> {
    let mut f = OpenOptions::new().create(true).append(true).open(path)?;
    let marker = DriftMarker { kind: "drift".into(), world_drifted: true };
    writeln!(f, "{}", serde_json::to_string(&marker)?)?;
    Ok(())
}

fn compute_world_drifted(
    pins_before: &BTreeMap<String, String>,
    pins_after: &BTreeMap<String, String>,
    expected_pins: &BTreeMap<String, String>,
    results: &[CaseRunResult],
) -> bool {
    pins_before != pins_after
        || pins_before != expected_pins
        || pins_after != expected_pins
        || results.iter().any(|r| r.world_drifted_at_turn)
}

fn append_jsonl(path: &Path, rec: &CaseRunResult) -> Result<()> {
    let mut f = OpenOptions::new().create(true).append(true).open(path)?;
    writeln!(f, "{}", serde_json::to_string(rec)?)?;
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
            wall_latency_ms: 100,
            turn_latency_ms: Some(90),
            cost_micros: None,
            agent_cost_micros: None,
            outcome: "idle".into(),
            infra_error: None,
            world_drifted_at_turn: drifted,
        }
    }

    #[test]
    fn resume_repairs_truncated_tail_preserves_drift_and_guards_provenance() {
        let dir = std::env::temp_dir().join(format!("memory-eval-resume-test-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let sidecar = dir.join("run.jsonl");

        let header = StreamHeader {
            kind: "header".into(),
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
        let (loaded, prior_drifted) = load_and_repair_sidecar(&sidecar, &header, &sel, 1).unwrap();
        assert_eq!(loaded.len(), 1);
        assert!(prior_drifted, "run-level drift marker must survive resume even when row1 was clean");

        // Append row2 and reload: BOTH row1 and row2 parse cleanly and drift stays true!
        let row2 = dummy_rec("ans-02", 1, false);
        append_jsonl(&sidecar, &row2).unwrap();
        let (reloaded, still_drifted) = load_and_repair_sidecar(&sidecar, &header, &sel, 1).unwrap();
        assert_eq!(reloaded.len(), 2);
        assert!(still_drifted);

        // Retried timeout row carrying world_drifted_at_turn=true must STILL preserve prior_world_drifted!
        let sidecar2 = dir.join("run_timeout_drift.jsonl");
        let mut timeout_row = dummy_rec("ans-01", 1, true);
        timeout_row.status = "timeout".into();
        fs::write(
            &sidecar2,
            format!(
                "{}\n{}\n",
                serde_json::to_string(&header).unwrap(),
                serde_json::to_string(&timeout_row).unwrap()
            ),
        )
        .unwrap();
        let (t_loaded, t_drifted) = load_and_repair_sidecar(&sidecar2, &header, &sel, 1).unwrap();
        assert_eq!(t_loaded.len(), 0, "timeout row should be retried");
        assert!(t_drifted, "drift from retried timeout row must be preserved");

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
}
