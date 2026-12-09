//! Version-stamped JSON scorecards, strict matched-case comparison, and provenance guards.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::Command;

use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};

use crate::fixture::StateCheckOutcome;
use crate::grade::GradeResult;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GitVersion {
    pub git_commit: String,
    pub git_branch: String,
    pub git_dirty: bool,
}

impl GitVersion {
    pub fn detect(dir: &Path) -> Self {
        let run = |args: &[&str]| -> Option<String> {
            Command::new("git")
                .current_dir(dir)
                .args(args)
                .output()
                .ok()
                .filter(|o| o.status.success())
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        };
        let git_commit = run(&["rev-parse", "HEAD"]).unwrap_or_else(|| "unknown".to_string());
        let git_branch = run(&["rev-parse", "--abbrev-ref", "HEAD"]).unwrap_or_else(|| "unknown".to_string());
        let git_dirty = run(&["status", "--porcelain"]).map(|s| !s.is_empty()).unwrap_or(false);
        Self { git_commit, git_branch, git_dirty }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GraderInfo {
    pub mode: String,
    /// SHA-256 fingerprint of the compiled grader implementation (`grade.rs` + `fixture.rs`),
    /// preventing `--resume` or `compare` from silently mixing grades across grader revisions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub impl_fingerprint: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub judge_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub judge_model: Option<String>,
}

/// Header stamped as line 1 of `<out>.jsonl` so `--resume` verifies full provenance strictly.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StreamHeader {
    pub kind: String,
    /// Unique identity generated once per brand-new evaluation run and persisted before any
    /// case dispatches, so independent runs against the same seed produce distinct turn
    /// dispatch IDs while `--resume` reuses the exact persisted identity.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
    pub seed_id: String,
    pub world_hash: String,
    pub cases_hash: String,
    pub grader: GraderInfo,
    pub order_seed: Option<u64>,
    pub trials: usize,
    pub selected_cases: Vec<String>,
}

/// Marker line appended to `<out>.jsonl` when run-level Brain pin drift is detected
/// (e.g. before the first turn or after the final turn) so `--resume` never clears `world_drifted`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DriftMarker {
    pub kind: String,
    pub world_drifted: bool,
}

/// Pre-dispatch intent appended to `<out>.jsonl` BEFORE posting a chat or routine turn
/// to the server, so `--resume` after an interruption reconciles the exact already-sent
/// request (same target chat, channel, and stable `msg_id`) instead of re-submitting a
/// duplicate turn with a new timestamped message ID.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DispatchIntent {
    pub kind: String,
    pub id: String,
    pub trial: usize,
    pub target_chat: String,
    pub target_fragment: String,
    pub target_channel: String,
    pub msg_id: String,
    pub trigger: String,
    pub dispatched_text: String,
    pub target_cursor_start: i64,
    pub work_cursor_start: i64,
    pub chat_cursor_start: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ledger_before: Option<(i64, i64)>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub pre_turn_pins: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub pre_turn_writes: BTreeMap<String, u64>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub pre_turn_commit_pins: BTreeMap<String, String>,
    #[serde(default)]
    pub pre_pin_mismatch: bool,
    #[serde(default)]
    pub retried_after_later_mutation: bool,
}

/// Concise per-step tool invocation metadata captured from `turn.step` records
/// so trace analysis can distinguish `fragment search` / `fragment write` / `fragment sync`
/// from raw `grep` or off-platform web calls.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolTraceEntry {
    pub tool: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ok: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub args_preview: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CaseRunResult {
    pub id: String,
    pub trial: usize,
    pub bucket: String,
    pub tracks: Vec<String>,
    pub chat: String,
    pub trigger: String,
    pub prompt: String,
    pub answer: String,
    #[serde(default)]
    pub visible_reply_count: usize,
    /// `scored` (normal turn), `infra_error`, `timeout`, `blocked` (sequence predecessor failed), or `not_applicable`.
    pub status: String,
    pub grade: GradeResult,
    pub tool_steps: usize,
    pub tools: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tool_trace: Vec<ToolTraceEntry>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub state_checks: Vec<StateCheckOutcome>,
    pub wall_latency_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub turn_latency_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cost_micros: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent_cost_micros: Option<i64>,
    pub outcome: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub infra_error: Option<String>,
    /// True if accessible Brain `main` pins did not match expected pins
    /// immediately before or after this case turn (preserved across `--resume`).
    #[serde(default)]
    pub world_drifted_at_turn: bool,
    /// Exact text dispatched to the agent (`routine_text` for routine triggers, `prompt` for chat)
    /// so offline `regrade` detects edits to dispatched instructions, not only descriptive prompts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dispatched_text: Option<String>,
    /// SHA-256 hash of `case.pre_turn_commits` when non-empty, verified by offline `regrade`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pre_turn_commits_hash: Option<String>,
    /// Pre-turn accessible Brain pins captured immediately before dispatching this turn (kept when
    /// `state_check_pending` is true so `--resume` can re-observe state without re-running the turn).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub pre_turn_pins: BTreeMap<String, String>,
    /// Pre-turn Brain `index_status.writes` counters captured before dispatching this turn (kept
    /// when `state_check_pending` is true so resumed `wait_brain_indexed` checks stay fresh).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub pre_turn_writes: BTreeMap<String, u64>,
    /// Post-turn accessible Brain pins observed immediately after this turn finished (kept when
    /// `state_check_pending` is true so `--resume` refuses to re-observe if later mutations moved HEAD).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub observed_post_turn_pins: BTreeMap<String, String>,
    /// True when the agent turn finished cleanly but remote state observation errored transiently
    /// (allowing `--resume` to re-run `evaluate_state_checks` on the saved answer + `pre_turn_pins`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub state_check_pending: bool,
    /// True when a non-scored row (e.g. a `state_check_pending` row invalidated by later mutations
    /// or missing post-turn HEAD pin evidence) is permanently resolved and MUST NOT be re-dispatched
    /// on subsequent `--resume` invocations.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub terminal: bool,
    /// Original row status preserved when offline `regrade` gates a dependent step to `blocked`,
    /// so a later regrade restoring the prerequisite only re-scores rows that were originally `scored`
    /// (never turning a `timeout` or `infra_error` row into a false PASS!).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pre_block_status: Option<String>,
    /// Original `grade.reasons` preserved alongside `pre_block_status` so unblocking a non-scored
    /// row (`timeout`/`infra_error`) restores its original failure reasons verbatim.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pre_block_reasons: Option<Vec<String>>,
    /// True when this sidecar record is a re-grade or pending-state-check resolution update rather
    /// than a new physical turn dispatch (so sidecar reload does NOT replay historical pins or add
    /// duplicate dispatch entries).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_regrade_update: bool,
    /// True when this attempt physically dispatched a turn to the agent (scored, timeout, or turn error).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub dispatched: bool,
    /// Authorized post-turn Brain `main` pin updates (from `pre_turn_commits` and `allowed_writes`)
    /// so `--resume` replays expected pins accurately without flagging false drift.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub post_turn_pins: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct GroupSummary {
    pub total: usize,
    pub applicable: usize,
    pub scored: usize,
    #[serde(default)]
    pub provisional_scored: usize,
    pub infra_errors: usize,
    pub timeouts: usize,
    #[serde(default)]
    pub blocked: usize,
    pub not_applicable: usize,
    pub passed: usize,
    /// End-to-end pass rate (`passed / applicable`) — counts timeouts & infra errors as failures so regressions never hide!
    pub end_to_end_pass_rate: f64,
    /// Scored-only pass rate (`passed / scored`).
    pub scored_pass_rate: f64,
    pub avg_tool_steps: f64,
    pub p50_latency_ms: u64,
    pub p95_latency_ms: u64,
    pub total_cost_micros: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EvalReport {
    pub schema_version: u32,
    pub timestamp_utc: String,
    pub seed_id: String,
    pub harness_version: GitVersion,
    pub stack_version: GitVersion,
    pub fixture_name: String,
    pub as_of_date: String,
    pub world_hash: String,
    pub cases_hash: String,
    pub scale: u8,
    pub noise_seed: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ablate: Option<String>,
    pub principal_mode: String,
    pub target_url: String,
    pub computer_image: String,
    #[serde(default)]
    pub computer_models: BTreeMap<String, String>,
    pub configured_runtime: String,
    pub configured_tier: String,
    pub model_label: String,
    pub seed_mode: String,
    pub grader: GraderInfo,
    pub trials: usize,
    pub order_seed: Option<u64>,
    /// Observed chronological dispatch order (`"<case_id>#t<trial>"`) across initial run and any
    /// `--resume` retries. Empty on legacy pre-v3 reports (which serialized `cases` sorted by key).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub execution_order: Vec<String>,
    pub partial: bool,
    pub world_drifted: bool,
    pub tool_histogram: BTreeMap<String, usize>,
    pub overall: GroupSummary,
    pub by_bucket: BTreeMap<String, GroupSummary>,
    pub by_ticket: BTreeMap<String, GroupSummary>,
    pub cases: Vec<CaseRunResult>,
}

impl EvalReport {
    #[allow(clippy::type_complexity)]
    pub fn summarize(
        cases: &[CaseRunResult],
    ) -> (
        GroupSummary,
        BTreeMap<String, GroupSummary>,
        BTreeMap<String, GroupSummary>,
        BTreeMap<String, usize>,
    ) {
        let refs: Vec<&CaseRunResult> = cases.iter().collect();
        let overall = summarize_refs(&refs);

        let mut bucket_map: BTreeMap<String, Vec<&CaseRunResult>> = BTreeMap::new();
        let mut ticket_map: BTreeMap<String, Vec<&CaseRunResult>> = BTreeMap::new();
        let mut tool_hist: BTreeMap<String, usize> = BTreeMap::new();
        for c in cases {
            bucket_map.entry(c.bucket.clone()).or_default().push(c);
            for t in &c.tracks {
                ticket_map.entry(t.clone()).or_default().push(c);
            }
            for tool in &c.tools {
                *tool_hist.entry(tool.clone()).or_insert(0) += 1;
            }
        }

        let by_bucket = bucket_map.into_iter().map(|(k, v)| (k, summarize_refs(&v))).collect();
        let by_ticket = ticket_map.into_iter().map(|(k, v)| (k, summarize_refs(&v))).collect();
        (overall, by_bucket, by_ticket, tool_hist)
    }

    pub fn print_summary(&self) {
        println!("\n=== Fragment Memory Eval Scorecard (v3) ===");
        println!(
            "Stack    : {} ({}{}) | Harness: {}",
            short_sha(&self.stack_version.git_commit),
            self.stack_version.git_branch,
            if self.stack_version.git_dirty { ", dirty" } else { "" },
            short_sha(&self.harness_version.git_commit)
        );
        println!(
            "World    : {} (scale={}, seed={}, as_of={}, principals={}, ablate={:?}) | world={} cases={}",
            self.fixture_name,
            self.scale,
            self.noise_seed,
            self.as_of_date,
            self.principal_mode,
            self.ablate,
            short_sha(&self.world_hash),
            short_sha(&self.cases_hash)
        );
        println!(
            "Runtime  : configured={} (tier={}, image={}) | Model label: {} | Seed: {} | Grader: {}",
            self.configured_runtime,
            self.configured_tier,
            self.computer_image,
            self.model_label,
            self.seed_mode,
            self.grader.mode
        );
        if self.world_drifted {
            println!("WARNING  : Brain main pins drifted during this run!");
        }
        if self.partial {
            println!("NOTE     : Partial run (--only or --bucket filter active).");
        }
        if self.overall.provisional_scored > 0 {
            println!(
                "NOTE     : {}/{} scored cases are PROVISIONAL (judge_recommended=true graded without LLM judge; pass --judge-url for rubric grading).",
                self.overall.provisional_scored, self.overall.scored
            );
        }
        let cost_str = match self.overall.total_cost_micros {
            Some(c) => format!("${:.4}", c as f64 / 1_000_000.0),
            None => "n/a".to_string(),
        };
        println!(
            "\nOVERALL  : {}/{} end-to-end ({:.1}%) | {}/{} scored ({:.1}%) | timeouts={} infra_err={} blocked={} n/a={} | avg steps={:.2} | p50={:.1}s | cost={cost_str}",
            self.overall.passed,
            self.overall.applicable,
            self.overall.end_to_end_pass_rate * 100.0,
            self.overall.passed,
            self.overall.scored,
            self.overall.scored_pass_rate * 100.0,
            self.overall.timeouts,
            self.overall.infra_errors,
            self.overall.blocked,
            self.overall.not_applicable,
            self.overall.avg_tool_steps,
            self.overall.p50_latency_ms as f64 / 1000.0,
        );

        println!("\nBy Bucket:");
        for (bucket, s) in &self.by_bucket {
            println!(
                "  {bucket:<12} {:>2}/{:<2} e2e ({:>5.1}%) | scored {:>2}/{:<2} | steps {:>4.2} | p50 {:>5.1}s | err/to {}/{}",
                s.passed,
                s.applicable,
                s.end_to_end_pass_rate * 100.0,
                s.passed,
                s.scored,
                s.avg_tool_steps,
                s.p50_latency_ms as f64 / 1000.0,
                s.infra_errors,
                s.timeouts
            );
        }

        println!("\nBy Tracked Ticket:");
        for (ticket, s) in &self.by_ticket {
            println!(
                "  {ticket:<12} {:>2}/{:<2} e2e ({:>5.1}%) | steps {:>4.2} | p50 {:>5.1}s",
                s.passed,
                s.applicable,
                s.end_to_end_pass_rate * 100.0,
                s.avg_tool_steps,
                s.p50_latency_ms as f64 / 1000.0
            );
        }
    }
}

fn short_sha(s: &str) -> &str {
    &s[..s.len().min(10)]
}

fn summarize_refs(cases: &[&CaseRunResult]) -> GroupSummary {
    if cases.is_empty() {
        return GroupSummary::default();
    }
    let total = cases.len();
    let mut scored_cases = Vec::new();
    let mut infra_errors = 0usize;
    let mut timeouts = 0usize;
    let mut blocked = 0usize;
    let mut not_applicable = 0usize;

    for c in cases {
        match c.status.as_str() {
            "scored" => scored_cases.push(*c),
            "timeout" => timeouts += 1,
            "blocked" => blocked += 1,
            "not_applicable" => not_applicable += 1,
            _ => infra_errors += 1,
        }
    }

    // `blocked` rows remain in `applicable` (only harness-excluded `not_applicable` is subtracted)
    // so failing an episode prerequisite cannot shrink the denominator and inflate end-to-end pass rate.
    let applicable = total - not_applicable;
    let scored = scored_cases.len();
    let provisional_scored = scored_cases.iter().filter(|c| c.grade.provisional).count();
    let passed = scored_cases.iter().filter(|c| c.grade.passed).count();
    let end_to_end_pass_rate = if applicable > 0 { passed as f64 / applicable as f64 } else { 0.0 };
    let scored_pass_rate = if scored > 0 { passed as f64 / scored as f64 } else { 0.0 };
    let avg_tool_steps = if scored > 0 {
        scored_cases.iter().map(|c| c.tool_steps as f64).sum::<f64>() / scored as f64
    } else {
        0.0
    };
    let mut latencies: Vec<u64> = scored_cases
        .iter()
        .map(|c| c.turn_latency_ms.unwrap_or(c.wall_latency_ms))
        .collect();
    latencies.sort_unstable();
    let p50_latency_ms = percentile(&latencies, 50);
    let p95_latency_ms = percentile(&latencies, 95);

    let costs: Vec<i64> = cases.iter().filter_map(|c| c.cost_micros).collect();
    let total_cost_micros = if costs.is_empty() { None } else { Some(costs.into_iter().sum()) };

    GroupSummary {
        total,
        applicable,
        scored,
        provisional_scored,
        infra_errors,
        timeouts,
        blocked,
        not_applicable,
        passed,
        end_to_end_pass_rate,
        scored_pass_rate,
        avg_tool_steps,
        p50_latency_ms,
        p95_latency_ms,
        total_cost_micros,
    }
}

fn percentile(sorted: &[u64], pct: usize) -> u64 {
    if sorted.is_empty() {
        return 0;
    }
    let idx = ((sorted.len() - 1) * pct) / 100;
    sorted[idx]
}

#[derive(Debug, Clone)]
pub struct CompareMetrics {
    pub matched_pairs: usize,
    pub only_base_pairs: Vec<String>,
    pub only_cand_pairs: Vec<String>,
    pub mixed_grader_pairs: Vec<String>,
    pub base_e2e: GroupSummary,
    pub cand_e2e: GroupSummary,
    pub joint_pairs: usize,
    pub base_joint: GroupSummary,
    pub cand_joint: GroupSummary,
    pub improved: Vec<String>,
    pub regressed: Vec<String>,
    pub status_changed: Vec<String>,
    pub warnings: Vec<String>,
}

/// Computes strict matched `(case_id, trial)` comparison metrics with full provenance guards.
pub fn compute_compare_metrics(base: &EvalReport, cand: &EvalReport, force: bool) -> Result<CompareMetrics> {
    let mut mismatches = Vec::new();
    if base.world_hash != cand.world_hash {
        mismatches.push(format!(
            "world_hash differs ({} vs {})",
            short_sha(&base.world_hash),
            short_sha(&cand.world_hash)
        ));
    }
    if base.cases_hash != cand.cases_hash {
        mismatches.push(format!(
            "cases_hash differs ({} vs {})",
            short_sha(&base.cases_hash),
            short_sha(&cand.cases_hash)
        ));
    }
    if base.ablate != cand.ablate {
        mismatches.push(format!("ablate differs ({:?} vs {:?})", base.ablate, cand.ablate));
    }
    if base.principal_mode != cand.principal_mode {
        mismatches.push(format!("principal_mode differs ({} vs {})", base.principal_mode, cand.principal_mode));
    }
    if base.seed_mode != cand.seed_mode {
        mismatches.push(format!("seed_mode differs ({} vs {})", base.seed_mode, cand.seed_mode));
    }
    if base.grader != cand.grader {
        mismatches.push(format!("grader differs ({:?} vs {:?})", base.grader, cand.grader));
    }
    if base.order_seed != cand.order_seed {
        mismatches.push(format!("order_seed differs ({:?} vs {:?})", base.order_seed, cand.order_seed));
    }
    if base.partial != cand.partial {
        mismatches.push(format!("partial run mismatch ({} vs {})", base.partial, cand.partial));
    }
    if base.world_drifted || cand.world_drifted {
        mismatches.push(format!("world_drifted detected (base={}, cand={})", base.world_drifted, cand.world_drifted));
    }

    // Match strictly on `(case_id, trial)` pairs for BOTH end-to-end and jointly-scored metrics
    // so an extra passing trial on candidate can NEVER inflate the baseline-vs-candidate delta!
    let base_by_pair: BTreeMap<(&str, usize), &CaseRunResult> =
        base.cases.iter().map(|c| ((c.id.as_str(), c.trial), c)).collect();
    let cand_by_pair: BTreeMap<(&str, usize), &CaseRunResult> =
        cand.cases.iter().map(|c| ((c.id.as_str(), c.trial), c)).collect();
    let base_pairs: BTreeSet<(&str, usize)> = base_by_pair.keys().copied().collect();
    let cand_pairs: BTreeSet<(&str, usize)> = cand_by_pair.keys().copied().collect();
    let matched_pairs: BTreeSet<(&str, usize)> = base_pairs.intersection(&cand_pairs).copied().collect();
    let matched_labels: BTreeSet<String> = matched_pairs
        .iter()
        .map(|(id, t)| format!("{id}#t{t}"))
        .collect();
    if !base.execution_order.is_empty() || !cand.execution_order.is_empty() {
        let mut order_mismatch = false;
        if !base.execution_order.is_empty() && !cand.execution_order.is_empty() {
            let base_dispatched: BTreeSet<&str> = base.execution_order.iter().map(String::as_str).collect();
            let cand_dispatched: BTreeSet<&str> = cand.execution_order.iter().map(String::as_str).collect();
            // Compare relative dispatch order (including repeated-retry multiplicity!) strictly over
            // labels dispatched in BOTH reports so a candidate whose prerequisite failed (blocking its
            // dependent) or whose turn wasn't dispatched on one side remains comparable end-to-end!
            let common_dispatched: BTreeSet<&str> = base_dispatched
                .intersection(&cand_dispatched)
                .copied()
                .filter(|k| matched_labels.contains(*k))
                .collect();
            let base_order: Vec<&str> = base
                .execution_order
                .iter()
                .map(String::as_str)
                .filter(|k| common_dispatched.contains(k))
                .collect();
            let cand_order: Vec<&str> = cand
                .execution_order
                .iter()
                .map(String::as_str)
                .filter(|k| common_dispatched.contains(k))
                .collect();
            if base_order != cand_order {
                order_mismatch = true;
            }
        }
        // Always refuse any repeated physical dispatch (`count > 1`) on matched pairs — whether
        // one side retried (`[A,B]` vs `[A,B,B]`, `[]` vs `[A,A]`) or both sides retried
        // (`[A,B,B]` vs `[A,B,B]`) — because retried turns pollute agent/brain state.
        let mut base_counts: BTreeMap<&str, usize> = BTreeMap::new();
        for k in &base.execution_order {
            if matched_labels.contains(k.as_str()) {
                *base_counts.entry(k.as_str()).or_insert(0) += 1;
            }
        }
        let mut cand_counts: BTreeMap<&str, usize> = BTreeMap::new();
        for k in &cand.execution_order {
            if matched_labels.contains(k.as_str()) {
                *cand_counts.entry(k.as_str()).or_insert(0) += 1;
            }
        }
        let has_repeated_dispatch = matched_labels.iter().any(|lbl| {
            let bc = base_counts.get(lbl.as_str()).copied().unwrap_or(0);
            let cc = cand_counts.get(lbl.as_str()).copied().unwrap_or(0);
            bc > 1 || cc > 1
        });
        if order_mismatch || has_repeated_dispatch {
            mismatches.push("case execution order differs between reports".to_string());
        }
    }
    let only_base_pairs: Vec<String> = base_pairs
        .difference(&cand_pairs)
        .map(|(id, t)| format!("{id}#t{t}"))
        .collect();
    let only_cand_pairs: Vec<String> = cand_pairs
        .difference(&base_pairs)
        .map(|(id, t)| format!("{id}#t{t}"))
        .collect();

    // Detect matched scored pairs that mixed LLM-judge verdicts with deterministic fallback grades
    // (e.g. transient HTTP 503 on one side) so a judge outage can NEVER appear as an improvement/regression!
    let mut mixed_pair_keys: BTreeSet<(&str, usize)> = BTreeSet::new();
    for pair in &matched_pairs {
        let b = base_by_pair[pair];
        let c = cand_by_pair[pair];
        if b.status == "scored"
            && c.status == "scored"
            && (b.grade.judge_passed.is_some() != c.grade.judge_passed.is_some()
                || b.grade.judge_error.is_some() != c.grade.judge_error.is_some())
        {
            mixed_pair_keys.insert(*pair);
        }
    }
    let mixed_grader_pairs: Vec<String> = mixed_pair_keys
        .iter()
        .map(|(id, t)| format!("{id}#t{t}"))
        .collect();
    if !mixed_grader_pairs.is_empty() {
        mismatches.push(format!(
            "mixed judge vs fallback grades on matched pairs ({}): {}",
            mixed_grader_pairs.len(),
            mixed_grader_pairs.join(", ")
        ));
    }

    if !mismatches.is_empty() && !force {
        bail!(
            "refusing apples-to-oranges comparison (pass --force to override):\n  - {}",
            mismatches.join("\n  - ")
        );
    }
    if matched_pairs.is_empty() {
        bail!("no overlapping (case_id, trial) pairs between baseline and candidate reports");
    }

    let like_for_like_pairs: BTreeSet<(&str, usize)> =
        matched_pairs.difference(&mixed_pair_keys).copied().collect();
    let base_matched: Vec<&CaseRunResult> = base
        .cases
        .iter()
        .filter(|c| like_for_like_pairs.contains(&(c.id.as_str(), c.trial)))
        .collect();
    let cand_matched: Vec<&CaseRunResult> = cand
        .cases
        .iter()
        .filter(|c| like_for_like_pairs.contains(&(c.id.as_str(), c.trial)))
        .collect();
    let base_e2e = summarize_refs(&base_matched);
    let cand_e2e = summarize_refs(&cand_matched);

    let base_scored_keys: BTreeSet<(&str, usize)> = base_matched
        .iter()
        .filter(|c| c.status == "scored")
        .map(|c| (c.id.as_str(), c.trial))
        .collect();
    let cand_scored_keys: BTreeSet<(&str, usize)> = cand_matched
        .iter()
        .filter(|c| c.status == "scored")
        .map(|c| (c.id.as_str(), c.trial))
        .collect();
    let joint_keys: BTreeSet<(&str, usize)> = base_scored_keys.intersection(&cand_scored_keys).copied().collect();
    let base_joint: Vec<&CaseRunResult> = base_matched
        .iter()
        .copied()
        .filter(|c| joint_keys.contains(&(c.id.as_str(), c.trial)))
        .collect();
    let cand_joint: Vec<&CaseRunResult> = cand_matched
        .iter()
        .copied()
        .filter(|c| joint_keys.contains(&(c.id.as_str(), c.trial)))
        .collect();
    let bj = summarize_refs(&base_joint);
    let cj = summarize_refs(&cand_joint);

    // End-to-end per-case pass rates strictly over like-for-like matched `(case_id, trial)` pairs!
    fn e2e_by_id<'a>(list: &[&'a CaseRunResult]) -> BTreeMap<&'a str, (usize, usize, Vec<&'a str>)> {
        let mut m: BTreeMap<&'a str, (usize, usize, Vec<&'a str>)> = BTreeMap::new();
        for c in list {
            if c.status == "not_applicable" {
                continue;
            }
            let e = m.entry(c.id.as_str()).or_insert((0, 0, Vec::new()));
            e.1 += 1;
            if c.status == "scored" && c.grade.passed {
                e.0 += 1;
                e.2.push("pass");
            } else if c.status == "scored" {
                e.2.push("fail");
            } else {
                e.2.push(c.status.as_str());
            }
        }
        m
    }
    let br = e2e_by_id(&base_matched);
    let cr = e2e_by_id(&cand_matched);
    let matched_ids: BTreeSet<&str> = like_for_like_pairs.iter().map(|(id, _)| *id).collect();

    let mut improved = Vec::new();
    let mut regressed = Vec::new();
    let mut status_changed = Vec::new();
    for id in &matched_ids {
        if let (Some((bp, bt, bs)), Some((cp, ct, cs))) = (br.get(id), cr.get(id)) {
            if *bt > 0 && *ct > 0 {
                let brate = *bp as f64 / *bt as f64;
                let crate_ = *cp as f64 / *ct as f64;
                if crate_ > brate + 1e-9 {
                    improved.push(format!("{id} ({bp}/{bt}->{cp}/{ct})"));
                } else if crate_ + 1e-9 < brate {
                    regressed.push(format!("{id} ({bp}/{bt}->{cp}/{ct}; {:?}->{:?})", bs, cs));
                } else if bs != cs {
                    status_changed.push(format!("{id} ({:?}->{:?})", bs, cs));
                }
            }
        }
    }

    Ok(CompareMetrics {
        matched_pairs: like_for_like_pairs.len(),
        only_base_pairs,
        only_cand_pairs,
        mixed_grader_pairs,
        base_e2e,
        cand_e2e,
        joint_pairs: joint_keys.len(),
        base_joint: bj,
        cand_joint: cj,
        improved,
        regressed,
        status_changed,
        warnings: mismatches,
    })
}

/// Compares two scorecards strictly on **matched `(case_id, trial)` pairs** with full provenance guards.
pub fn compare_reports(base: &EvalReport, cand: &EvalReport, force: bool) -> Result<()> {
    let m = compute_compare_metrics(base, cand, force)?;

    println!("=== Fragment Memory Eval Comparison (Matched (case_id, trial) Pairs) ===");
    println!(
        "Baseline : stack={} ({}) | runtime={} tier={} model={} | seed={} ablate={:?}",
        short_sha(&base.stack_version.git_commit),
        base.stack_version.git_branch,
        base.configured_runtime,
        base.configured_tier,
        base.model_label,
        base.seed_mode,
        base.ablate
    );
    println!(
        "Candidate: stack={} ({}) | runtime={} tier={} model={} | seed={} ablate={:?}",
        short_sha(&cand.stack_version.git_commit),
        cand.stack_version.git_branch,
        cand.configured_runtime,
        cand.configured_tier,
        cand.model_label,
        cand.seed_mode,
        cand.ablate
    );
    if !m.warnings.is_empty() {
        println!("WARNING (--force): {}", m.warnings.join("; "));
    }
    if !m.only_base_pairs.is_empty() {
        println!("OMITTED in candidate ({}): {}", m.only_base_pairs.len(), m.only_base_pairs.join(", "));
    }
    if !m.only_cand_pairs.is_empty() {
        println!("ADDED in candidate   ({}): {}", m.only_cand_pairs.len(), m.only_cand_pairs.join(", "));
    }
    if !m.mixed_grader_pairs.is_empty() {
        println!(
            "MIXED GRADER (excluded from like-for-like delta, {}): {}",
            m.mixed_grader_pairs.len(),
            m.mixed_grader_pairs.join(", ")
        );
    }

    if m.matched_pairs == 0 || m.base_e2e.applicable == 0 || m.cand_e2e.applicable == 0 {
        println!("\nEND-TO-END (0 applicable like-for-like matched pairs): N/A");
    } else {
        println!(
            "\nEND-TO-END ({} matched pairs, timeouts/errors count as fail): {:.1}% -> {:.1}% ({:+.1} pp) | err/to {}/{} -> {}/{}",
            m.matched_pairs,
            m.base_e2e.end_to_end_pass_rate * 100.0,
            m.cand_e2e.end_to_end_pass_rate * 100.0,
            (m.cand_e2e.end_to_end_pass_rate - m.base_e2e.end_to_end_pass_rate) * 100.0,
            m.base_e2e.infra_errors,
            m.base_e2e.timeouts,
            m.cand_e2e.infra_errors,
            m.cand_e2e.timeouts
        );
    }
    if m.joint_pairs == 0 {
        println!("JOINTLY SCORED (0 like-for-like pairs): N/A");
    } else {
        println!(
            "JOINTLY SCORED ({} pairs): {:.1}% -> {:.1}% ({:+.1} pp) | steps {:.2} -> {:.2} ({:+.2}) | p50 {:.1}s -> {:.1}s ({:+.1}s)",
            m.joint_pairs,
            m.base_joint.scored_pass_rate * 100.0,
            m.cand_joint.scored_pass_rate * 100.0,
            (m.cand_joint.scored_pass_rate - m.base_joint.scored_pass_rate) * 100.0,
            m.base_joint.avg_tool_steps,
            m.cand_joint.avg_tool_steps,
            m.cand_joint.avg_tool_steps - m.base_joint.avg_tool_steps,
            m.base_joint.p50_latency_ms as f64 / 1000.0,
            m.cand_joint.p50_latency_ms as f64 / 1000.0,
            (m.cand_joint.p50_latency_ms as f64 - m.base_joint.p50_latency_ms as f64) / 1000.0
        );
    }

    println!("\nImproved       ({}): {}", m.improved.len(), if m.improved.is_empty() { "none".into() } else { m.improved.join(", ") });
    println!("Regressed      ({}): {}", m.regressed.len(), if m.regressed.is_empty() { "none".into() } else { m.regressed.join(", ") });
    if !m.status_changed.is_empty() {
        println!("Status changed ({}): {}", m.status_changed.len(), m.status_changed.join(", "));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_case(id: &str, trial: usize, status: &str, passed: bool) -> CaseRunResult {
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
            status: status.into(),
            grade: GradeResult {
                passed,
                deterministic_passed: passed,
                provisional: false,
                reasons: vec![],
                judge_passed: None,
                judge_reason: None,
                judge_error: None,
            },
            tool_steps: 2,
            tools: vec!["terminal".into()],
            tool_trace: vec![],
            state_checks: vec![],
            wall_latency_ms: 1500,
            turn_latency_ms: Some(1200),
            cost_micros: Some(5000),
            agent_cost_micros: Some(4000),
            outcome: if status == "scored" { "idle".into() } else { status.into() },
            infra_error: None,
            world_drifted_at_turn: false,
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
            dispatched: status == "scored" || status == "timeout",
            post_turn_pins: BTreeMap::new(),
        }
    }

    fn mk_report(cases: Vec<CaseRunResult>, cases_hash: &str, ablate: Option<&str>, partial: bool) -> EvalReport {
        let (overall, by_bucket, by_ticket, tool_histogram) = EvalReport::summarize(&cases);
        EvalReport {
            schema_version: 3,
            timestamp_utc: "1".into(),
            seed_id: "s1".into(),
            harness_version: GitVersion { git_commit: "aaa".into(), git_branch: "main".into(), git_dirty: false },
            stack_version: GitVersion { git_commit: "bbb".into(), git_branch: "main".into(), git_dirty: false },
            fixture_name: "kestrel-v2".into(),
            as_of_date: "2026-10-30".into(),
            world_hash: "wh1".into(),
            cases_hash: cases_hash.into(),
            scale: 1,
            noise_seed: 42,
            ablate: ablate.map(str::to_string),
            principal_mode: "multi".into(),
            target_url: "http://127.0.0.1:8790".into(),
            computer_image: "hermes".into(),
            computer_models: BTreeMap::new(),
            configured_runtime: "hermes".into(),
            configured_tier: "medium".into(),
            model_label: "test".into(),
            seed_mode: "live-feedback".into(),
            grader: GraderInfo {
                mode: "deterministic".into(),
                impl_fingerprint: Some("fp-v1".into()),
                judge_url: None,
                judge_model: None,
            },
            trials: 1,
            order_seed: None,
            execution_order: vec![],
            partial,
            world_drifted: false,
            tool_histogram,
            overall,
            by_bucket,
            by_ticket,
            cases,
        }
    }

    #[test]
    fn compare_guards_cases_hash_ablate_judge_url_and_unpaired_trials() {
        let base = mk_report(vec![mk_case("c1", 1, "scored", true), mk_case("c2", 1, "scored", false)], "ch1", None, false);
        let diff_cases = mk_report(vec![mk_case("c1", 1, "scored", true), mk_case("c2", 1, "scored", false)], "ch2", None, false);
        assert!(compare_reports(&base, &diff_cases, false).is_err(), "must refuse cases_hash mismatch");

        let diff_ablate = mk_report(vec![mk_case("c1", 1, "scored", true), mk_case("c2", 1, "scored", false)], "ch1", Some("chats"), false);
        assert!(compare_reports(&base, &diff_ablate, false).is_err(), "must refuse ablate mismatch");

        // Changing judge_url while keeping judge_model must be refused.
        let mut j1 = mk_report(vec![mk_case("c1", 1, "scored", true)], "ch1", None, false);
        j1.grader = GraderInfo {
            mode: "deterministic+judge".into(),
            impl_fingerprint: Some("fp-v1".into()),
            judge_url: Some("http://judge-a/v1".into()),
            judge_model: Some("m1".into()),
        };
        let mut j2 = j1.clone();
        j2.grader.judge_url = Some("http://judge-b/v1".into());
        assert!(compare_reports(&j1, &j2, false).is_err(), "must refuse judge_url mismatch");

        // Changing only the grader implementation fingerprint (identical cases_hash and judge config)
        // must be refused by default and allowed only under --force.
        let mut g2 = base.clone();
        g2.grader.impl_fingerprint = Some("fp-v2".into());
        assert!(
            compare_reports(&base, &g2, false).is_err(),
            "must refuse grader impl_fingerprint mismatch"
        );
        assert!(
            compare_reports(&base, &g2, true).is_ok(),
            "--force must allow overriding grader impl_fingerprint mismatch"
        );

        // Fail turning into timeout must keep end_to_end_pass_rate at 50% (NOT jump to 100%!).
        let with_timeout = mk_report(vec![mk_case("c1", 1, "scored", true), mk_case("c2", 1, "timeout", false)], "ch1", None, false);
        assert!((with_timeout.overall.end_to_end_pass_rate - 0.5).abs() < 1e-9);
        assert!(compare_reports(&base, &with_timeout, false).is_ok());

        // Unpaired candidate trial 2 (passing) must NOT inflate end-to-end delta over shared trial 1 (both failing)!
        let b_one = mk_report(vec![mk_case("c1", 1, "scored", false)], "ch1", None, false);
        let c_two = mk_report(vec![mk_case("c1", 1, "scored", false), mk_case("c1", 2, "scored", true)], "ch1", None, false);
        let m = compute_compare_metrics(&b_one, &c_two, false).unwrap();
        assert_eq!(m.matched_pairs, 1);
        assert_eq!(m.only_cand_pairs, vec!["c1#t2".to_string()]);
        assert!((m.base_e2e.end_to_end_pass_rate - 0.0).abs() < 1e-9);
        assert!((m.cand_e2e.end_to_end_pass_rate - 0.0).abs() < 1e-9);
        assert!(m.improved.is_empty());

        // Mixing an LLM-judge fail with an HTTP-503 deterministic fallback pass must be refused by default
        // and excluded from like-for-like deltas under --force!
        let mut judged_fail = mk_case("adv-01", 1, "scored", false);
        judged_fail.grade.judge_passed = Some(false);
        let mut fallback_pass = mk_case("adv-01", 1, "scored", true);
        fallback_pass.grade.provisional = true;
        fallback_pass.grade.judge_error = Some("HTTP 503".into());
        let mut r_base = mk_report(vec![judged_fail], "ch1", None, false);
        let mut r_cand = mk_report(vec![fallback_pass], "ch1", None, false);
        r_base.grader = GraderInfo {
            mode: "deterministic+judge".into(),
            impl_fingerprint: Some("fp-v1".into()),
            judge_url: Some("http://j/v1".into()),
            judge_model: Some("m1".into()),
        };
        r_cand.grader = r_base.grader.clone();
        assert!(compare_reports(&r_base, &r_cand, false).is_err(), "must refuse mixed judge vs fallback comparison");
        let mf = compute_compare_metrics(&r_base, &r_cand, true).unwrap();
        assert_eq!(mf.mixed_grader_pairs, vec!["adv-01#t1".to_string()]);
        assert_eq!(mf.matched_pairs, 0);
        assert!(mf.improved.is_empty());

        // Legacy report (no execution_order, sorted cases) vs new report (with execution_order,
        // matching order_seed) must remain comparable, while two new reports with different
        // observed execution_order must be refused!
        let legacy = mk_report(vec![mk_case("c1", 1, "scored", true), mk_case("c2", 1, "scored", true)], "ch1", None, false);
        let mut modern_a = mk_report(vec![mk_case("c2", 1, "scored", true), mk_case("c1", 1, "scored", true)], "ch1", None, false);
        modern_a.execution_order = vec!["c2#t1".into(), "c1#t1".into()];
        assert!(
            compare_reports(&legacy, &modern_a, false).is_ok(),
            "legacy report without execution_order must remain comparable with modern report"
        );
        let mut modern_b = modern_a.clone();
        modern_b.execution_order = vec!["c1#t1".into(), "c2#t1".into()];
        assert!(
            compare_reports(&modern_a, &modern_b, false).is_err(),
            "two reports with different observed execution_order must be refused"
        );

        // Candidate failing a prerequisite (leaving dependent blocked & undispatched) must remain comparable!
        let mut base_ep = mk_report(
            vec![mk_case("ep-write", 1, "scored", true), mk_case("ep-recall", 1, "scored", true)],
            "ch1",
            None,
            false,
        );
        base_ep.execution_order = vec!["ep-write#t1".into(), "ep-recall#t1".into()];
        let mut cand_ep = mk_report(
            vec![mk_case("ep-write", 1, "scored", false), mk_case("ep-recall", 1, "blocked", false)],
            "ch1",
            None,
            false,
        );
        cand_ep.execution_order = vec!["ep-write#t1".into()];
        assert!(
            compare_reports(&base_ep, &cand_ep, false).is_ok(),
            "ordinary regression where candidate blocks dependent must be comparable"
        );

        // Candidate retrying a dispatched case (`A, B, B` vs `A, B`) OR retrying a case that
        // baseline never dispatched (`A, B, B` vs `A`) must be refused!
        let mut retried = modern_a.clone();
        retried.execution_order = vec!["c2#t1".into(), "c1#t1".into(), "c1#t1".into()];
        assert!(
            compare_reports(&modern_a, &retried, false).is_err(),
            "repeated dispatch retry (`A,B,B` vs `A,B`) must be refused"
        );
        let mut base_one = base_ep.clone();
        base_one.cases[1] = mk_case("ep-recall", 1, "blocked", false);
        base_one.execution_order = vec!["ep-write#t1".into()];
        let mut cand_dup_b = base_ep.clone();
        cand_dup_b.execution_order = vec!["ep-write#t1".into(), "ep-recall#t1".into(), "ep-recall#t1".into()];
        assert!(
            compare_reports(&base_one, &cand_dup_b, false).is_err(),
            "repeated dispatch of a case never dispatched on the other side must be refused"
        );
        // Repeated dispatch versus an empty execution_order (`[A, A]` vs `[]`) must also be refused!
        let mut zero_dispatched = mk_report(vec![mk_case("c1", 1, "infra_error", false)], "ch1", None, false);
        zero_dispatched.execution_order = vec![];
        let mut two_dispatched = mk_report(vec![mk_case("c1", 1, "scored", true)], "ch1", None, false);
        two_dispatched.execution_order = vec!["c1#t1".into(), "c1#t1".into()];
        assert!(
            compare_reports(&zero_dispatched, &two_dispatched, false).is_err(),
            "repeated dispatch vs empty execution_order must be refused"
        );
        // Repeated dispatch on BOTH sides (`[A,B,B]` vs `[A,B,B]`) must also be refused without `--force`.
        assert!(
            compare_reports(&retried, &retried, false).is_err(),
            "repeated dispatch on both sides must be refused without --force"
        );
    }
}
