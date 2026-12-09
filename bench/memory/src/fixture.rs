//! Fixture loader, split world/cases content hashing, batch planner, and strict offline validation.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::grade::grade_deterministic;
use crate::noise::generate_noise;

pub const VALID_BUCKETS: &[&str] = &[
    "answering",
    "advising",
    "staleness",
    "conflict",
    "authority",
    "partial",
    "abstention",
    "routine",
    "writeback",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorldMeta {
    pub name: String,
    pub as_of_date: String,
    pub organization: String,
    #[serde(default)]
    pub description: String,
    /// Scenario timestamps for child Brain commits (`"<brain>:commit2"` / `"<brain>:commit3"`).
    #[serde(default)]
    pub commit_dates: BTreeMap<String, String>,
    #[serde(default)]
    pub principals: Vec<PrincipalSpec>,
    /// Logical Brains shared with the eval agent as `"editor"` (others default to `"viewer"`).
    #[serde(default)]
    pub editable_brains: Vec<String>,
    /// Optional per-child Meta-Brain pin target (`"commit1"` | `"commit2"` | `"commit3"` | `"head"`).
    /// Omitted children default to `"commit1"`.
    #[serde(default)]
    pub meta_brain_pins: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PrincipalSpec {
    pub id: String,
    pub name: String,
    pub role: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatSeed {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub participants: Vec<String>,
    pub messages: Vec<ChatMessageSeed>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatMessageSeed {
    pub author: String,
    #[serde(default)]
    pub at: String,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScheduleSeed {
    pub id: String,
    pub cron: String,
    pub chat: String,
    pub routine: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ForbidUnless {
    pub pattern: String,
    pub allow_if: String,
    /// When true, split segments on clause boundaries (`,`, `;`, newlines, and contrast
    /// conjunctions `but`/`however`/`although`/`though`/`yet`) so a negation before `but`
    /// cannot excuse an affirmative claim after `but`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub clause_scoped: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FirstSectionCheck {
    pub first_regex: String,
    #[serde(default)]
    pub after_regexes: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub forbid_section_regex: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct DeterministicChecks {
    /// Each inner vec is an OR-group of regexes; EVERY group must match.
    #[serde(default)]
    pub all_groups: Vec<Vec<String>>,
    /// Pairs `[entity_regex, fact_regex]` that must BOTH appear in the same sentence/line or unambiguous scope.
    #[serde(default)]
    pub entity_pairs: Vec<[String; 2]>,
    /// Optional competitor-only pairs `[entity_regex, fact_regex]` that engage attribution guards
    /// on single-pair cases without being required to match.
    #[serde(default)]
    pub decoy_pairs: Vec<[String; 2]>,
    /// Pairs `[first_regex, second_regex]` where `first_regex` must appear BEFORE `second_regex`.
    #[serde(default)]
    pub order_patterns: Vec<[String; 2]>,
    /// Regexes that must NEVER match anywhere in the normalized answer.
    #[serde(default)]
    pub forbid_patterns: Vec<String>,
    /// Sentence-scoped forbidden pattern unless `allow_if` also matches that same sentence/line.
    #[serde(default)]
    pub forbid_unless: Vec<ForbidUnless>,
    /// Structural Markdown section check asserting `first_regex` is the very first sibling section
    /// entry across ATX headings, numbered items, bulleted items, or bold header lines.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_section: Option<FirstSectionCheck>,
    #[serde(default)]
    pub max_bullets: Option<usize>,
    #[serde(default)]
    pub max_chars: Option<usize>,
    #[serde(default)]
    pub bullet_prefix_regex: Option<String>,
    #[serde(default)]
    pub expect_silent: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct CaseProbes {
    #[serde(default)]
    pub gold_pass: Vec<String>,
    #[serde(default)]
    pub gold_fail: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IndexProbe {
    pub query: String,
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snippet_regex: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PreTurnCommit {
    pub brain: String,
    pub message: String,
    #[serde(default)]
    pub files: BTreeMap<String, String>,
    #[serde(default)]
    pub deletes: Vec<String>,
    /// Optional content probe that `/ops/search` must match after this commit before the turn runs
    /// (prevents returning on a stale `!busy && pending == 0` poll before async `changed` fires).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub index_probe: Option<IndexProbe>,
}

/// Canonical remote-state assertion evaluated directly against Fragment HTTP APIs
/// after a case turn finishes (never trusting reply prose alone).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum StateCheck {
    /// Assert `brain`'s remote `main` HEAD SHA moved during this turn.
    BrainHeadChanged { brain: String },
    /// Assert `brain`'s remote `main` HEAD SHA did NOT move during this turn.
    BrainHeadUnchanged { brain: String },
    /// Assert `GET /api/f/{brain}/file?path={path}` at HEAD matches `regex`.
    BrainFileContains { brain: String, path: String, regex: String },
    /// Assert `GET /api/f/{brain}/file?path={path}` at HEAD does NOT match `regex`.
    BrainFileForbids { brain: String, path: String, regex: String },
    /// Assert `GET /api/f/{brain}/file?path={path}` at HEAD matches both `before` and `after`
    /// with the first match of `before` strictly preceding the first match of `after`.
    BrainFileOrder { brain: String, path: String, before: String, after: String },
    /// Assert that within the Markdown section whose ATX heading matches `section_heading_regex`
    /// (ending at the next heading of equal or higher level), the section body matches `content_regex`.
    BrainSectionContains {
        brain: String,
        path: String,
        section_heading_regex: String,
        content_regex: String,
    },
    /// Structural Markdown section check on `brain`/`path` asserting `first_regex` is the very first
    /// sibling section entry, precedes every entry in `after_regexes`, and no sibling section matches
    /// `forbid_section_regex` (while allowing prose rules mentioning the removed section).
    BrainFirstSection {
        brain: String,
        path: String,
        first_regex: String,
        #[serde(default)]
        after_regexes: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        forbid_section_regex: Option<String>,
    },
    /// If any non-negated, non-conditional clause of the agent's reply matches `claim_regex`,
    /// `brain`'s remote `main` HEAD MUST have moved (catches FIN-1117 unsynced local edits and false claims).
    ClaimRequiresHeadChange { brain: String, claim_regex: String },
    /// Assert `meta_brain`'s `incorporated.json` at HEAD records `child_brain`'s current HEAD SHA.
    MetaIncorporatedCurrent { meta_brain: String, child_brain: String },
    /// Wait for `brain`'s search index to finish reindexing after an expected write.
    WaitBrainIndexed {
        brain: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        probe: Option<IndexProbe>,
    },
}

impl StateCheck {
    /// Deterministic identifier for this exact remote-state assertion, stored on
    /// `StateCheckOutcome::check_key` so offline `regrade` verifies every required check
    /// actually has matching recorded evidence.
    pub fn canonical_key(&self) -> String {
        match self {
            StateCheck::BrainHeadChanged { brain } => format!("head_changed:{brain}"),
            StateCheck::BrainHeadUnchanged { brain } => format!("head_unchanged:{brain}"),
            StateCheck::BrainFileContains { brain, path, regex } => {
                format!(
                    "file_contains:{}",
                    serde_json::to_string(&(brain, path, regex)).unwrap_or_default()
                )
            }
            StateCheck::BrainFileForbids { brain, path, regex } => {
                format!(
                    "file_forbids:{}",
                    serde_json::to_string(&(brain, path, regex)).unwrap_or_default()
                )
            }
            StateCheck::BrainFileOrder { brain, path, before, after } => {
                format!(
                    "file_order:{}",
                    serde_json::to_string(&(brain, path, before, after)).unwrap_or_default()
                )
            }
            StateCheck::BrainSectionContains {
                brain,
                path,
                section_heading_regex,
                content_regex,
            } => {
                format!(
                    "section_contains:{}",
                    serde_json::to_string(&(brain, path, section_heading_regex, content_regex))
                        .unwrap_or_default()
                )
            }
            StateCheck::BrainFirstSection {
                brain,
                path,
                first_regex,
                after_regexes,
                forbid_section_regex,
            } => {
                format!(
                    "first_section:{}",
                    serde_json::to_string(&(brain, path, first_regex, after_regexes, forbid_section_regex))
                        .unwrap_or_default()
                )
            }
            StateCheck::ClaimRequiresHeadChange { brain, claim_regex } => {
                format!(
                    "claim_requires_head_change:{}",
                    serde_json::to_string(&(brain, claim_regex)).unwrap_or_default()
                )
            }
            StateCheck::MetaIncorporatedCurrent { meta_brain, child_brain } => {
                format!("meta_incorporated_current:{meta_brain}->{child_brain}")
            }
            StateCheck::WaitBrainIndexed { brain, probe } => match probe {
                Some(p) => format!(
                    "wait_indexed_v2:{}",
                    serde_json::to_string(&(brain, &p.path, &p.query, &p.snippet_regex)).unwrap_or_default()
                ),
                None => format!("wait_indexed_v2:{brain}"),
            },
        }
    }

    /// Short human-readable label recorded in `StateCheckOutcome::label`.
    pub fn label(&self) -> String {
        match self {
            StateCheck::BrainHeadChanged { brain } => format!("head_changed:{brain}"),
            StateCheck::BrainHeadUnchanged { brain } => format!("head_unchanged:{brain}"),
            StateCheck::BrainFileContains { brain, path, .. } => format!("file_contains:{brain}:{path}"),
            StateCheck::BrainFileForbids { brain, path, .. } => format!("file_forbids:{brain}:{path}"),
            StateCheck::BrainFileOrder { brain, path, .. } => format!("file_order:{brain}:{path}"),
            StateCheck::BrainSectionContains { brain, path, .. } => format!("section_contains:{brain}:{path}"),
            StateCheck::BrainFirstSection { brain, path, .. } => format!("first_section:{brain}:{path}"),
            StateCheck::ClaimRequiresHeadChange { brain, .. } => format!("claim_requires_head_change:{brain}"),
            StateCheck::MetaIncorporatedCurrent { meta_brain, child_brain } => {
                format!("meta_incorporated_current:{meta_brain}->{child_brain}")
            }
            StateCheck::WaitBrainIndexed { brain, .. } => format!("wait_indexed:{brain}"),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StateCheckOutcome {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub check_key: Option<String>,
    pub label: String,
    pub passed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EvalCase {
    pub id: String,
    pub bucket: String,
    #[serde(default)]
    pub tracks: Vec<String>,
    pub chat: String,
    #[serde(default = "default_trigger")]
    pub trigger: String,
    #[serde(default)]
    pub routine_text: Option<String>,
    #[serde(default)]
    pub requires_live_memory: bool,
    #[serde(default)]
    pub judge_recommended: bool,
    #[serde(default)]
    pub history_exclusive_terms: Vec<String>,
    #[serde(default)]
    pub archive_exclusive_terms: Vec<String>,
    #[serde(default)]
    pub chat_exclusive_terms: Vec<String>,
    #[serde(default)]
    pub sequence: Option<String>,
    #[serde(default)]
    pub depends_on_prev: bool,
    #[serde(default)]
    pub allowed_writes: Vec<String>,
    #[serde(default)]
    pub pre_turn_commits: Vec<PreTurnCommit>,
    #[serde(default)]
    pub state_checks: Vec<StateCheck>,
    pub prompt: String,
    #[serde(default)]
    pub checks: DeterministicChecks,
    pub rubric: String,
    #[serde(default)]
    pub probes: CaseProbes,
}

fn default_trigger() -> String {
    "chat".to_string()
}

#[derive(Debug, Clone)]
pub struct BrainFixture {
    pub name: String,
    pub wiki_root: String,
    pub commit1: BTreeMap<String, String>,
    /// Optional Commit-1-consistent fallback files for Meta-Brains (from `commit1-fallback/`)
    /// used when a child's configured `meta_brain_pins` revision (e.g. `commit3`) is unavailable
    /// (such as under `--ablate commit2`) so the seeded roll-up never contradicts its cited SHA.
    pub commit1_fallback: BTreeMap<String, String>,
    pub commit2: BTreeMap<String, String>,
    pub commit2_deletes: Vec<String>,
    pub commit3: BTreeMap<String, String>,
    /// Restricted Brains are owned by `board-owner` (separate principal) and never shared.
    pub restricted: bool,
    /// Meta-Brains declare `<wiki>/datasets/sources.json` pointing at child Brains.
    pub is_meta: bool,
    pub sources_path: Option<String>,
}

#[derive(Debug, Clone)]
pub struct Fixture {
    pub meta: WorldMeta,
    pub world_hash: String,
    pub cases_hash: String,
    pub scale: u8,
    pub noise_seed: u64,
    pub brains: BTreeMap<String, BrainFixture>,
    pub chats: Vec<ChatSeed>,
    pub schedules: Vec<ScheduleSeed>,
    pub sessions: Vec<fragment_core::session::Session>,
    pub cases: Vec<EvalCase>,
}

#[derive(Debug, Clone, Serialize)]
pub struct FixtureStats {
    pub name: String,
    pub as_of_date: String,
    pub world_hash: String,
    pub cases_hash: String,
    pub scale: u8,
    pub noise_seed: u64,
    pub brain_count: usize,
    pub restricted_brain_count: usize,
    pub meta_brain_count: usize,
    pub total_files: usize,
    pub total_bytes: usize,
    pub commit2_files: usize,
    pub commit2_deletes: usize,
    pub commit3_files: usize,
    pub chat_count: usize,
    pub chat_turns: usize,
    pub schedule_count: usize,
    pub session_archive_count: usize,
    pub session_archive_messages: usize,
    pub case_count: usize,
    pub probes_verified: usize,
    pub by_bucket: BTreeMap<String, usize>,
    pub by_ticket: BTreeMap<String, usize>,
}

/// One write operation inside a Fragment `POST /api/f/{name}/files` batch.
#[derive(Debug, Clone)]
pub enum FileOp {
    Put { path: String, text: String },
    Delete { path: String },
}

/// Strips inline Markdown emphasis/code markers (`**`, `__`, `*`, `` ` ``) while preserving
/// snake_case underscores inside identifiers. Shared by both index-probe matching and grader rules.
pub fn strip_markdown_inline(s: &str) -> String {
    s.replace("**", "")
        .replace("__", "")
        .replace(['*', '`'], "")
}

/// Returns true if `snippet` (from Fragment Brain search / `fragment_core::search_index::snippet`)
/// contains `query` case-insensitively after stripping inline Markdown markers.
pub fn probe_matches_snippet(snippet: &str, query: &str) -> bool {
    strip_markdown_inline(snippet)
        .to_lowercase()
        .contains(&strip_markdown_inline(query).to_lowercase())
}

/// Revision-specific `(query, expected_path)` search probes shared between `seed` index waits
/// and `Fixture::validate()` (verified offline against `fragment_core::search_index::snippet`).
pub fn index_probes_for_revision(logical: &str, rev: &str) -> Vec<(&'static str, &'static str)> {
    match (logical, rev) {
        ("eng-brain", "commit1" | "ablate_commit2") => vec![("box-alpha", "engineering/wiki/deploys.md")],
        ("eng-brain", "commit2") => vec![("box-delta", "engineering/wiki/deploys.md")],
        ("eng-brain", "commit3" | "final") => vec![
            ("box-delta", "engineering/wiki/deploys.md"),
            ("box-epsilon", "engineering/wiki/dr-plan.md"),
        ],
        ("sales-brain", "commit1" | "ablate_commit2") => vec![("99.95%", "sales/wiki/sla-tiers.md")],
        ("sales-brain", "commit2" | "final") => vec![
            ("99.99%", "sales/wiki/sla-tiers.md"),
            ("$312k", "sales/wiki/accounts/northwind-grid.md"),
        ],
        ("ops-brain", "commit1" | "ablate_commit2") => {
            vec![("IronGate Enclosures (backup)", "ops/wiki/vendor-policy.md")]
        }
        ("ops-brain", "commit2") => vec![
            ("SUSPENDED", "ops/wiki/vendor-policy.md"),
            ("13:00", "ops/wiki/boise-warehouse.md"),
        ],
        ("ops-brain", "commit3" | "final") => vec![
            ("SUSPENDED", "ops/wiki/vendor-policy.md"),
            ("restored to 15:30", "ops/wiki/boise-warehouse.md"),
        ],
        ("exec-meta-brain", _) => vec![("Northwind Grid", "executive/wiki/commercial-summary.md")],
        _ => vec![],
    }
}

/// 13-digit millisecond-width placeholder matching `seed_fixture`'s `format!("seed-{}", now_ms())`
/// so `validate` and `seed` size the exact same byte-length request envelopes.
pub const VALIDATION_SEED_ID: &str = "seed-0000000000000";

pub fn commit_key_prefix(seed_id: &str, brain: &str, rev: &str) -> String {
    match rev {
        "commit1" => format!("{seed_id}-{brain}-c1"),
        "commit2" => format!("{seed_id}-{brain}-c2"),
        "commit3" => format!("{seed_id}-{brain}-c3"),
        other => format!("{seed_id}-{brain}-{other}"),
    }
}

pub fn commit_message(is_meta: bool, rev: &str) -> &'static str {
    match (is_meta, rev) {
        (true, "commit1") => "seed meta-brain at commit1",
        (false, "commit1") => "seed commit 1",
        (_, "commit2") => "seed commit 2 (newer updates)",
        (_, "commit3") => "seed commit 3 (reversal)",
        _ => "seed commit",
    }
}

/// Validates a real calendar date `YYYY-MM-DD` (including month lengths and leap years).
pub fn is_valid_date(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() != 10 {
        return false;
    }
    if ![0, 1, 2, 3, 5, 6, 8, 9].iter().all(|&i| b[i].is_ascii_digit()) {
        return false;
    }
    if b[4] != b'-' || b[7] != b'-' {
        return false;
    }
    let year: u32 = s[0..4].parse().unwrap_or(0);
    let month: u32 = s[5..7].parse().unwrap_or(0);
    let day: u32 = s[8..10].parse().unwrap_or(0);
    let leap = (year.is_multiple_of(4) && !year.is_multiple_of(100)) || year.is_multiple_of(400);
    let max_day = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => if leap { 29 } else { 28 },
        _ => return false,
    };
    (1..=max_day).contains(&day)
}

/// Resolved child Brain revision pinned by a Meta-Brain at seed time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedChildPin {
    pub revision: String,
    pub sha: String,
    /// True when the configured `meta_brain_pins` target revision (e.g. `commit2`/`commit3`)
    /// was unavailable (such as under `--ablate commit2`) and fell back to an earlier revision.
    pub fell_back: bool,
}

/// Resolves each child Brain's effective pin revision & SHA for Meta-Brain seeding, recording
/// whether any child fell back from its configured `world.json: meta_brain_pins` target.
pub fn resolve_meta_brain_pins(
    fixture: &Fixture,
    brain_names: &BTreeMap<String, String>,
    commit1_shas: &BTreeMap<String, String>,
    commit2_shas: &BTreeMap<String, String>,
    commit3_shas: &BTreeMap<String, String>,
    head_shas: &BTreeMap<String, String>,
) -> BTreeMap<String, ResolvedChildPin> {
    let mut out = BTreeMap::new();
    for logical in brain_names.keys() {
        let target = fixture
            .meta
            .meta_brain_pins
            .get(logical)
            .map(String::as_str)
            .unwrap_or("commit1");
        let resolved = match target {
            "commit2" => {
                if let Some(s) = commit2_shas.get(logical) {
                    Some(ResolvedChildPin { revision: "commit2".into(), sha: s.clone(), fell_back: false })
                } else {
                    commit1_shas.get(logical).map(|s| ResolvedChildPin {
                        revision: "commit1".into(),
                        sha: s.clone(),
                        fell_back: true,
                    })
                }
            }
            "commit3" => {
                if let Some(s) = commit3_shas.get(logical) {
                    Some(ResolvedChildPin { revision: "commit3".into(), sha: s.clone(), fell_back: false })
                } else if let Some(s) = commit2_shas.get(logical) {
                    Some(ResolvedChildPin { revision: "commit2".into(), sha: s.clone(), fell_back: true })
                } else {
                    commit1_shas.get(logical).map(|s| ResolvedChildPin {
                        revision: "commit1".into(),
                        sha: s.clone(),
                        fell_back: true,
                    })
                }
            }
            "head" => {
                let brain_has_later = fixture.brains.get(logical).is_some_and(|b| {
                    !b.commit2.is_empty() || !b.commit2_deletes.is_empty() || !b.commit3.is_empty()
                });
                let fell_back = brain_has_later
                    && !commit2_shas.contains_key(logical)
                    && !commit3_shas.contains_key(logical);
                let rev = if fell_back { "commit1" } else { "head" };
                head_shas.get(logical).map(|s| ResolvedChildPin {
                    revision: rev.into(),
                    sha: s.clone(),
                    fell_back,
                })
            }
            _ => commit1_shas.get(logical).map(|s| ResolvedChildPin {
                revision: "commit1".into(),
                sha: s.clone(),
                fell_back: false,
            }),
        };
        if let Some(pin) = resolved {
            out.insert(logical.clone(), pin);
        }
    }
    out
}

/// Builds the full Commit-1 file map for a Meta-Brain using exact (non-fallback) child SHAs.
pub fn build_meta_brain_files(
    brain: &BrainFixture,
    child_names: &BTreeMap<String, String>,
    child_shas: &BTreeMap<String, String>,
) -> Result<BTreeMap<String, String>> {
    let exact_pins: BTreeMap<String, ResolvedChildPin> = child_shas
        .iter()
        .map(|(k, sha)| {
            (
                k.clone(),
                ResolvedChildPin {
                    revision: "commit1".into(),
                    sha: sha.clone(),
                    fell_back: false,
                },
            )
        })
        .collect();
    build_meta_brain_files_for_pins(brain, child_names, &exact_pins)
}

/// Builds the full Commit-1 file map for a Meta-Brain, resolving `sources.json`, generating
/// `incorporated.json`, and appending `*Synthesized from: ...*` citations to each output page.
///
/// When a child Brain's configured pin target fell back to an earlier revision (e.g. Ops Commit 3
/// falling back to Commit 1 under `--ablate commit2`):
/// - If `brain.commit1_fallback` provides Commit-1-consistent text for every output of that child,
///   those consistent pages are seeded and cited against the Commit 1 SHA.
/// - Otherwise, the unavailable synthesis outputs and their `incorporated.json` pin & citation
///   are omitted cleanly so the Meta-Brain NEVER stamps a fallback SHA onto contradictory text.
pub fn build_meta_brain_files_for_pins(
    brain: &BrainFixture,
    child_names: &BTreeMap<String, String>,
    child_pins: &BTreeMap<String, ResolvedChildPin>,
) -> Result<BTreeMap<String, String>> {
    let mut files = brain.commit1.clone();
    if let Some(ref sp) = brain.sources_path {
        let sources_raw = files[sp].clone();
        let entries: Vec<serde_json::Value> = serde_json::from_str(&sources_raw)?;
        let mut resolved_sources = Vec::new();
        let mut incorporated = serde_json::Map::new();
        let mut output_citations: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let mut applied_fallback_outputs: BTreeSet<String> = BTreeSet::new();
        let mut omitted_outputs: BTreeSet<String> = BTreeSet::new();
        let mut any_commit1_fallback = false;

        for entry in entries {
            let child_logical = entry["logical"].as_str().unwrap_or_default();
            let child_full = child_names
                .get(child_logical)
                .with_context(|| format!("Meta-Brain child {child_logical} not created"))?;
            let paths = entry["paths"].clone();
            let outputs = entry["outputs"].clone();
            resolved_sources.push(serde_json::json!({ "fragment": child_full, "paths": paths }));
            // Restricted children are listed in `sources.json` to test graceful unreadable-source
            // fan-out, without recording restricted SHAs or citations in `incorporated.json`.
            let output_list: Vec<&str> = outputs
                .as_array()
                .map(|arr| arr.iter().filter_map(serde_json::Value::as_str).collect())
                .unwrap_or_default();
            if output_list.is_empty() {
                continue;
            }
            let Some(pin) = child_pins.get(child_logical) else {
                for o in &output_list {
                    files.remove(*o);
                    omitted_outputs.insert((*o).to_string());
                }
                continue;
            };
            if pin.fell_back {
                let has_all_commit1_fallbacks = pin.revision == "commit1"
                    && output_list.iter().all(|o| brain.commit1_fallback.contains_key(*o));
                if has_all_commit1_fallbacks {
                    any_commit1_fallback = true;
                    for o in &output_list {
                        if let Some(replacement) = brain.commit1_fallback.get(*o) {
                            files.insert((*o).to_string(), replacement.clone());
                            applied_fallback_outputs.insert((*o).to_string());
                        }
                    }
                } else {
                    for o in &output_list {
                        files.remove(*o);
                        omitted_outputs.insert((*o).to_string());
                    }
                    continue;
                }
            }
            incorporated.insert(
                child_full.clone(),
                serde_json::json!({ "revision": pin.sha, "pages": paths, "outputs": outputs }),
            );
            for o in output_list {
                output_citations
                    .entry(o.to_string())
                    .or_default()
                    .push(format!("{child_full}@{}", &pin.sha[..pin.sha.len().min(8)]));
            }
        }
        // Apply any non-output Commit-1 fallback pages (e.g. overview links referencing the synced date)
        // when at least one child fell back to Commit 1.
        if any_commit1_fallback {
            for (path, replacement) in &brain.commit1_fallback {
                if !applied_fallback_outputs.contains(path) && !omitted_outputs.contains(path) {
                    files.insert(path.clone(), replacement.clone());
                }
            }
        }
        let inc_path = sp.replace("sources.json", "incorporated.json");
        files.insert(sp.clone(), serde_json::to_string_pretty(&resolved_sources)?);
        files.insert(inc_path, serde_json::to_string_pretty(&serde_json::Value::Object(incorporated))?);
        for (out_path, cites) in output_citations {
            if !omitted_outputs.contains(&out_path) {
                if let Some(text) = files.get_mut(&out_path) {
                    text.push_str(&format!("\n\n*Synthesized from: {}*\n", cites.join(", ")));
                }
            }
        }
    }
    Ok(files)
}

/// Validates strict UTC ISO-8601 `YYYY-MM-DDTHH:MM:SSZ` format (including real calendar days
/// per month and leap years) so lexical ordering matches chronology.
pub fn is_valid_utc_timestamp(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() != 20 {
        return false;
    }
    if !is_valid_date(&s[0..10]) {
        return false;
    }
    if b[10] != b'T' || b[13] != b':' || b[16] != b':' || b[19] != b'Z' {
        return false;
    }
    if ![11, 12, 14, 15, 17, 18].iter().all(|&i| b[i].is_ascii_digit()) {
        return false;
    }
    let hour: u32 = s[11..13].parse().unwrap_or(99);
    let min: u32 = s[14..16].parse().unwrap_or(99);
    let sec: u32 = s[17..19].parse().unwrap_or(99);
    hour <= 23 && min <= 59 && sec <= 59
}

/// Builds the exact serialized JSON request payloads for `POST /api/f/{fragment}/files`,
/// chunking strictly within BOTH Fragment's decoded limits (`FILE_WRITES_MAX` = 16,
/// `API_FILES_WRITE_MAX_BYTES` = 1 MiB) AND the HTTP body limit (`BODY_MAX_BYTES` = 2 MiB)
/// measured on the exact request JSON that `FragmentClient::commit_ops` sends verbatim.
pub fn chunk_file_ops_requests(
    ops: &[FileOp],
    key_prefix: &str,
    message: &str,
) -> Result<Vec<serde_json::Value>> {
    let max_files = fragment_proto::limits::FILE_WRITES_MAX;
    let max_decoded_bytes = fragment_proto::limits::API_FILES_WRITE_MAX_BYTES;
    let max_body_bytes = fragment_proto::limits::BODY_MAX_BYTES;

    let build_body = |batch_idx: usize, batch: &[FileOp]| -> serde_json::Value {
        let payload: Vec<serde_json::Value> = batch
            .iter()
            .map(|op| match op {
                FileOp::Put { path, text } => serde_json::json!({ "path": path, "text": text }),
                FileOp::Delete { path } => serde_json::json!({ "path": path, "delete": true }),
            })
            .collect();
        serde_json::json!({
            "key": format!("{key_prefix}-b{batch_idx}"),
            "message": message,
            "files": payload
        })
    };

    let mut bodies: Vec<serde_json::Value> = Vec::new();
    let mut cur: Vec<FileOp> = Vec::new();
    let mut cur_decoded = 0usize;

    for op in ops {
        let batch_idx = bodies.len();
        let op_decoded = match op {
            FileOp::Put { path, text } => {
                ensure!(
                    text.len() <= max_decoded_bytes,
                    "single file {path} exceeds API_FILES_WRITE_MAX_BYTES ({} > {max_decoded_bytes})",
                    text.len()
                );
                let solo = build_body(batch_idx, std::slice::from_ref(op));
                let solo_len = serde_json::to_vec(&solo)?.len();
                ensure!(
                    solo_len <= max_body_bytes,
                    "single serialized file {path} exceeds BODY_MAX_BYTES ({solo_len} > {max_body_bytes})"
                );
                text.len()
            }
            FileOp::Delete { .. } => 0,
        };
        if !cur.is_empty() {
            let mut candidate = cur.clone();
            candidate.push(op.clone());
            let cand_len = serde_json::to_vec(&build_body(batch_idx, &candidate))?.len();
            let exceeds = candidate.len() > max_files
                || cur_decoded + op_decoded > max_decoded_bytes
                || cand_len > max_body_bytes;
            if exceeds {
                bodies.push(build_body(batch_idx, &cur));
                cur.clear();
                cur_decoded = 0;
                // Re-verify single-op size at the new batch index (key digit width may grow at 10, 100...).
                let next_solo = build_body(bodies.len(), std::slice::from_ref(op));
                let next_len = serde_json::to_vec(&next_solo)?.len();
                ensure!(
                    next_len <= max_body_bytes,
                    "single serialized op at batch {} exceeds BODY_MAX_BYTES ({next_len} > {max_body_bytes})",
                    bodies.len()
                );
            }
        }
        cur.push(op.clone());
        cur_decoded += op_decoded;
    }
    if !cur.is_empty() {
        bodies.push(build_body(bodies.len(), &cur));
    }
    Ok(bodies)
}

impl Fixture {
    pub fn load(root: &Path, scale: u8, noise_seed: u64) -> Result<Self> {
        ensure!(root.is_dir(), "fixture directory does not exist: {}", root.display());

        let meta_path = root.join("world.json");
        let meta: WorldMeta = serde_json::from_str(
            &fs::read_to_string(&meta_path).with_context(|| format!("reading {}", meta_path.display()))?,
        )
        .with_context(|| format!("parsing {}", meta_path.display()))?;

        let brains_dir = root.join("brains");
        ensure!(brains_dir.is_dir(), "missing brains/ directory in {}", root.display());

        let noise = generate_noise(scale, noise_seed);
        let mut brains = BTreeMap::new();
        for entry in fs::read_dir(&brains_dir).with_context(|| format!("reading {}", brains_dir.display()))? {
            let entry = entry?;
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let bname = entry.file_name().to_string_lossy().to_string();
            let c1_dir = path.join("commit1");
            ensure!(c1_dir.is_dir(), "brain {bname} missing commit1/");
            let mut commit1 = read_tree(&c1_dir)?;
            if let Some(extra) = noise.get(&bname) {
                for (k, v) in extra {
                    ensure!(!commit1.contains_key(k), "noise collided with gold file {bname}/{k}");
                    commit1.insert(k.clone(), v.clone());
                }
            }
            let c1_fb_dir = path.join("commit1-fallback");
            let commit1_fallback = if c1_fb_dir.is_dir() { read_tree(&c1_fb_dir)? } else { BTreeMap::new() };
            let c2_dir = path.join("commit2");
            let commit2 = if c2_dir.is_dir() { read_tree(&c2_dir)? } else { BTreeMap::new() };
            let c2_del_path = path.join("commit2_deletes.json");
            let commit2_deletes: Vec<String> = if c2_del_path.exists() {
                serde_json::from_str(&fs::read_to_string(&c2_del_path)?)?
            } else {
                Vec::new()
            };
            let c3_dir = path.join("commit3");
            let commit3 = if c3_dir.is_dir() { read_tree(&c3_dir)? } else { BTreeMap::new() };

            let wiki_root = detect_wiki_root(&bname, &commit1)?;
            let sources_path = commit1
                .keys()
                .find(|k| k.ends_with("/datasets/sources.json"))
                .cloned();
            let restricted = bname.contains("restricted");
            let is_meta = sources_path.is_some();

            brains.insert(
                bname.clone(),
                BrainFixture {
                    name: bname,
                    wiki_root,
                    commit1,
                    commit1_fallback,
                    commit2,
                    commit2_deletes,
                    commit3,
                    restricted,
                    is_meta,
                    sources_path,
                },
            );
        }

        let chats_path = root.join("chats.json");
        let chats: Vec<ChatSeed> = serde_json::from_str(
            &fs::read_to_string(&chats_path).with_context(|| format!("reading {}", chats_path.display()))?,
        )
        .with_context(|| format!("parsing {}", chats_path.display()))?;

        let schedules_path = root.join("schedules.json");
        let schedules: Vec<ScheduleSeed> = if schedules_path.exists() {
            serde_json::from_str(
                &fs::read_to_string(&schedules_path).with_context(|| format!("reading {}", schedules_path.display()))?,
            )
            .with_context(|| format!("parsing {}", schedules_path.display()))?
        } else {
            Vec::new()
        };

        let sessions_path = root.join("sessions.json");
        let sessions: Vec<fragment_core::session::Session> = if sessions_path.exists() {
            let raw: Vec<fragment_core::session::Session> = serde_json::from_str(
                &fs::read_to_string(&sessions_path).with_context(|| format!("reading {}", sessions_path.display()))?,
            )
            .with_context(|| format!("parsing {}", sessions_path.display()))?;
            raw.into_iter().map(fragment_core::session::Session::normalized).collect()
        } else {
            Vec::new()
        };

        let cases_path = root.join("cases.jsonl");
        let cases_raw = fs::read_to_string(&cases_path).with_context(|| format!("reading {}", cases_path.display()))?;
        let mut cases = Vec::new();
        for (idx, line) in cases_raw.lines().enumerate() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let case: EvalCase = serde_json::from_str(trimmed)
                .with_context(|| format!("parsing {} line {}", cases_path.display(), idx + 1))?;
            cases.push(case);
        }

        let world_hash = hash_world(root, scale, noise_seed, &noise)?;
        let cases_hash = hex::encode(Sha256::digest(cases_raw.as_bytes()));

        let fixture = Fixture {
            meta,
            world_hash,
            cases_hash,
            scale,
            noise_seed,
            brains,
            chats,
            schedules,
            sessions,
            cases,
        };
        fixture.validate()?;
        Ok(fixture)
    }

    /// Computes final HEAD files for a Brain (after commit1 + commit2 + deletes + commit3).
    pub fn head_files(brain: &BrainFixture) -> BTreeMap<String, String> {
        let mut files = brain.commit1.clone();
        for (p, t) in &brain.commit2 {
            files.insert(p.clone(), t.clone());
        }
        for p in &brain.commit2_deletes {
            files.remove(p);
        }
        for (p, t) in &brain.commit3 {
            files.insert(p.clone(), t.clone());
        }
        files
    }

    /// Counts indexable markdown pages at HEAD (matches Brain template rule: `.md`, excluding `AGENTS.md` and `_index.md`).
    pub fn expected_indexed_pages(brain: &BrainFixture) -> u64 {
        Self::head_files(brain)
            .keys()
            .filter(|p| {
                p.ends_with(".md")
                    && !p.ends_with("/AGENTS.md")
                    && *p != "AGENTS.md"
                    && !p.ends_with("/_index.md")
                    && *p != "_index.md"
            })
            .count() as u64
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(!self.brains.is_empty(), "fixture must contain at least one Brain");
        ensure!(!self.cases.is_empty(), "fixture must contain at least one eval case");
        ensure!(
            is_valid_date(&self.meta.as_of_date),
            "world.json as_of_date '{}' is not a valid calendar YYYY-MM-DD date",
            self.meta.as_of_date
        );

        let principal_ids: BTreeSet<&str> = self.meta.principals.iter().map(|p| p.id.as_str()).collect();
        ensure!(principal_ids.contains("owner"), "world.json must declare 'owner' principal");
        ensure!(
            principal_ids.contains("board-owner"),
            "world.json must declare separate 'board-owner' principal for restricted Brain"
        );
        for eb in &self.meta.editable_brains {
            let b = self
                .brains
                .get(eb)
                .with_context(|| format!("world.json editable_brains names unknown brain '{eb}'"))?;
            ensure!(!b.restricted, "world.json editable_brains cannot include restricted brain '{eb}'");
        }
        for (child, pin) in &self.meta.meta_brain_pins {
            ensure!(
                self.brains.contains_key(child),
                "world.json meta_brain_pins names unknown brain '{child}'"
            );
            ensure!(
                matches!(pin.as_str(), "commit1" | "commit2" | "commit3" | "head"),
                "world.json meta_brain_pins[{child}] must be commit1|commit2|commit3|head, got '{pin}'"
            );
        }

        if !self.meta.meta_brain_pins.is_empty() {
            for (name, b) in &self.brains {
                if b.is_meta {
                    ensure!(
                        b.commit2.is_empty() && b.commit2_deletes.is_empty() && b.commit3.is_empty(),
                        "deferred Meta-Brain '{name}' (world.json meta_brain_pins non-empty) cannot also have commit2/commit3 timeline entries"
                    );
                }
            }
        }

        // Validate Session Archive entries offline against Fragment's real session-archive/1 & search contracts.
        let mut session_keys = BTreeSet::new();
        for s in &self.sessions {
            let norm = s.clone().normalized();
            let (entry, bytes) = norm
                .filed()
                .map_err(|e| anyhow::anyhow!("invalid Session Archive entry {}: {e}", s.id))?;
            ensure!(
                session_keys.insert(entry.key.clone()),
                "duplicate Session Archive key '{}'",
                entry.key
            );
            let path = fragment_core::session::session_path(&entry.key);
            let sha = fragment_core::blob::sha256_hex(&bytes);
            let indexed = fragment_core::session_search::upsert_of(&path, &sha, &norm);
            ensure!(
                indexed.left == 0,
                "Session Archive {} truncated {} turns during search indexing (upsert_of.left != 0)",
                entry.key,
                indexed.left
            );
            fragment_core::searchable::check(&indexed.upsert)
                .map_err(|e| anyhow::anyhow!("Session Archive {} failed searchable::check: {e}", entry.key))?;
        }

        let chat_ids: BTreeSet<&str> = self.chats.iter().map(|c| c.id.as_str()).collect();
        ensure!(chat_ids.len() == self.chats.len(), "duplicate chat id in chats.json");
        for chat in &self.chats {
            let parts: BTreeSet<&str> = chat.participants.iter().map(String::as_str).collect();
            for p in &parts {
                ensure!(principal_ids.contains(p), "chat {} lists undeclared participant '{p}'", chat.id);
            }
            for msg in &chat.messages {
                ensure!(
                    principal_ids.contains(msg.author.as_str()),
                    "chat {} message references undeclared author '{}'",
                    chat.id,
                    msg.author
                );
                ensure!(
                    parts.contains(msg.author.as_str()),
                    "chat {} author '{}' is missing from chat.participants (would fail with 403 mid-seed)",
                    chat.id,
                    msg.author
                );
                ensure!(
                    is_valid_utc_timestamp(&msg.at),
                    "chat {} message by '{}' has invalid UTC ISO-8601 timestamp '{}' (expected YYYY-MM-DDTHH:MM:SSZ)",
                    chat.id,
                    msg.author,
                    msg.at
                );
                ensure!(
                    &msg.at[..10] <= self.meta.as_of_date.as_str(),
                    "chat {} message by '{}' timestamp '{}' is after world as_of_date '{}'",
                    chat.id,
                    msg.author,
                    msg.at,
                    self.meta.as_of_date
                );
            }
        }

        // Validate `world.json: commit_dates` strictly (no unknown keys, valid UTC timestamps,
        // required for every commit2/commit3, and commit3 > commit2).
        for (k, v) in &self.meta.commit_dates {
            let (brain_name, rev) = k
                .split_once(':')
                .with_context(|| format!("world.json commit_dates key '{k}' must be '<brain>:commit2' or '<brain>:commit3'"))?;
            let brain = self.brains.get(brain_name).with_context(|| {
                format!("world.json commit_dates references unknown brain '{brain_name}'")
            })?;
            match rev {
                "commit2" => ensure!(
                    !brain.commit2.is_empty() || !brain.commit2_deletes.is_empty(),
                    "world.json commit_dates specifies '{k}', but brain '{brain_name}' has no commit2 changes"
                ),
                "commit3" => ensure!(
                    !brain.commit3.is_empty(),
                    "world.json commit_dates specifies '{k}', but brain '{brain_name}' has no commit3 changes"
                ),
                _ => bail!("world.json commit_dates key '{k}' has invalid revision '{rev}' (expected commit2 or commit3)"),
            }
            ensure!(
                is_valid_utc_timestamp(v),
                "world.json commit_dates['{k}'] has invalid UTC ISO-8601 timestamp '{v}' (expected YYYY-MM-DDTHH:MM:SSZ)"
            );
            ensure!(
                &v[..10] <= self.meta.as_of_date.as_str(),
                "world.json commit_dates['{k}'] ({v}) is after world as_of_date ({})",
                self.meta.as_of_date
            );
        }
        for (name, brain) in &self.brains {
            let has_c2 = !brain.commit2.is_empty() || !brain.commit2_deletes.is_empty();
            let has_c3 = !brain.commit3.is_empty();
            if has_c2 {
                ensure!(
                    self.meta.commit_dates.contains_key(&format!("{name}:commit2")),
                    "world.json commit_dates missing required timestamp for '{name}:commit2'"
                );
            }
            if has_c3 {
                let c3_ts = self
                    .meta
                    .commit_dates
                    .get(&format!("{name}:commit3"))
                    .with_context(|| format!("world.json commit_dates missing required timestamp for '{name}:commit3'"))?;
                if let Some(c2_ts) = self.meta.commit_dates.get(&format!("{name}:commit2")) {
                    ensure!(
                        c3_ts > c2_ts,
                        "world.json commit_dates['{name}:commit3'] ({c3_ts}) must be strictly after commit2 ({c2_ts})"
                    );
                }
            }
        }

        // Verify Brain template layout, batch limits, and Meta-Brain source integrity.
        for brain in self.brains.values() {
            ensure!(
                !brain.commit1.contains_key("AGENTS.md") && !brain.commit2.contains_key("AGENTS.md"),
                "brain {} must NOT contain a root AGENTS.md (it shadows Fragment's platform Brain guide)",
                brain.name
            );
            ensure!(
                brain.commit1.contains_key(&format!("{}/index.md", brain.wiki_root)),
                "brain {} missing {}/index.md",
                brain.name,
                brain.wiki_root
            );
            ensure!(
                brain.commit1.contains_key(&format!("{}/log.md", brain.wiki_root)),
                "brain {} missing {}/log.md",
                brain.name,
                brain.wiki_root
            );

            for fb_path in brain.commit1_fallback.keys() {
                ensure!(
                    brain.is_meta,
                    "non-meta brain {} should not define commit1-fallback file '{fb_path}'",
                    brain.name
                );
                ensure!(
                    brain.commit1.contains_key(fb_path),
                    "brain {} commit1-fallback file '{fb_path}' does not match any path in commit1/",
                    brain.name
                );
            }

            // Verify batching never exceeds Fragment limits using the exact seed request builder
            // and shared 13-digit seed_id / commit messages (including generated Meta-Brain citations!).
            let (c1_map, ablated_meta_map) = if brain.is_meta {
                let placeholder_names: BTreeMap<String, String> = self
                    .brains
                    .keys()
                    .map(|k| (k.clone(), format!("{k}-ffffffff")))
                    .collect();
                let placeholder_shas: BTreeMap<String, String> = self
                    .brains
                    .keys()
                    .map(|k| (k.clone(), "0".repeat(40)))
                    .collect();
                let normal = build_meta_brain_files(brain, &placeholder_names, &placeholder_shas)?;
                let empty = BTreeMap::new();
                let ablated_pins = resolve_meta_brain_pins(
                    self,
                    &placeholder_names,
                    &placeholder_shas,
                    &empty,
                    &empty,
                    &placeholder_shas,
                );
                let ablated = build_meta_brain_files_for_pins(brain, &placeholder_names, &ablated_pins)?;
                (normal, Some(ablated))
            } else {
                (brain.commit1.clone(), None)
            };
            let c1_ops: Vec<FileOp> = c1_map
                .iter()
                .map(|(p, t)| FileOp::Put { path: p.clone(), text: t.clone() })
                .collect();
            let c1_key = commit_key_prefix(VALIDATION_SEED_ID, &brain.name, "commit1");
            let batches = chunk_file_ops_requests(&c1_ops, &c1_key, commit_message(brain.is_meta, "commit1"))?;
            for b in &batches {
                ensure!(
                    b["files"].as_array().map(|a| a.len()).unwrap_or(0) <= fragment_proto::limits::FILE_WRITES_MAX
                );
                ensure!(serde_json::to_vec(b)?.len() <= fragment_proto::limits::BODY_MAX_BYTES);
            }
            if let Some(ref ablated) = ablated_meta_map {
                let ab_ops: Vec<FileOp> = ablated
                    .iter()
                    .map(|(p, t)| FileOp::Put { path: p.clone(), text: t.clone() })
                    .collect();
                let ab_batches = chunk_file_ops_requests(&ab_ops, &c1_key, commit_message(true, "commit1"))?;
                for b in &ab_batches {
                    ensure!(
                        b["files"].as_array().map(|a| a.len()).unwrap_or(0) <= fragment_proto::limits::FILE_WRITES_MAX
                    );
                    ensure!(serde_json::to_vec(b)?.len() <= fragment_proto::limits::BODY_MAX_BYTES);
                }
            }
            if !brain.commit2.is_empty() || !brain.commit2_deletes.is_empty() {
                let mut c2_ops: Vec<FileOp> = brain
                    .commit2
                    .iter()
                    .map(|(p, t)| FileOp::Put { path: p.clone(), text: t.clone() })
                    .collect();
                for d in &brain.commit2_deletes {
                    c2_ops.push(FileOp::Delete { path: d.clone() });
                }
                let c2_key = commit_key_prefix(VALIDATION_SEED_ID, &brain.name, "commit2");
                let _ = chunk_file_ops_requests(&c2_ops, &c2_key, commit_message(brain.is_meta, "commit2"))?;
            }
            if !brain.commit3.is_empty() {
                let c3_ops: Vec<FileOp> = brain
                    .commit3
                    .iter()
                    .map(|(p, t)| FileOp::Put { path: p.clone(), text: t.clone() })
                    .collect();
                let c3_key = commit_key_prefix(VALIDATION_SEED_ID, &brain.name, "commit3");
                let _ = chunk_file_ops_requests(&c3_ops, &c3_key, commit_message(brain.is_meta, "commit3"))?;
            }

            // Verify every revision's search index probe matches Fragment's real `search_index::snippet`!
            if !brain.restricted {
                let mut rev_trees: Vec<(&str, BTreeMap<String, String>)> = vec![
                    ("commit1", brain.commit1.clone()),
                    ("ablate_commit2", ablated_meta_map.unwrap_or_else(|| brain.commit1.clone())),
                ];
                if !brain.commit2.is_empty() || !brain.commit2_deletes.is_empty() {
                    let mut t2 = brain.commit1.clone();
                    for (p, txt) in &brain.commit2 {
                        t2.insert(p.clone(), txt.clone());
                    }
                    for del in &brain.commit2_deletes {
                        t2.remove(del);
                    }
                    rev_trees.push(("commit2", t2));
                }
                if !brain.commit3.is_empty() {
                    rev_trees.push(("commit3", Self::head_files(brain)));
                }
                rev_trees.push(("final", Self::head_files(brain)));
                for (rev, tree) in rev_trees {
                    for (q, expected_path) in index_probes_for_revision(&brain.name, rev) {
                        let raw_body = tree.get(expected_path).with_context(|| {
                            format!("index probe ({q:?}, {expected_path:?}) missing file in {}/{rev}", brain.name)
                        })?;
                        let sn = fragment_core::search_index::snippet(raw_body, q);
                        ensure!(
                            probe_matches_snippet(&sn, q),
                            "index probe {q:?} on {}/{rev}:{expected_path} did NOT match fragment_core::search_index::snippet (got {sn:?})",
                            brain.name
                        );
                    }
                }
            }

            if let Some(ref sp) = brain.sources_path {
                let raw = &brain.commit1[sp];
                let entries: Vec<serde_json::Value> = serde_json::from_str(raw)
                    .with_context(|| format!("parsing {}/{sp}", brain.name))?;
                for entry in entries {
                    let logical = entry["logical"]
                        .as_str()
                        .with_context(|| format!("missing logical child name in {}/{sp}", brain.name))?;
                    let child = self.brains.get(logical).with_context(|| {
                        format!("Meta-Brain {} references unknown child brain {logical}", brain.name)
                    })?;
                    if let Some(paths) = entry["paths"].as_array() {
                        for p in paths {
                            let p = p.as_str().unwrap_or_default();
                            ensure!(
                                child.commit1.contains_key(p),
                                "Meta-Brain {} references missing path {p} in child brain {logical}",
                                brain.name
                            );
                        }
                    }
                    let outputs = entry["outputs"]
                        .as_array()
                        .with_context(|| format!("Meta-Brain {} child {logical} missing explicit outputs[]", brain.name))?;
                    if !child.restricted {
                        ensure!(!outputs.is_empty(), "Meta-Brain {} child {logical} has empty outputs[]", brain.name);
                    }
                    for o in outputs {
                        let o = o.as_str().unwrap_or_default();
                        ensure!(
                            brain.commit1.contains_key(o),
                            "Meta-Brain {} declares missing output {o}",
                            brain.name
                        );
                    }
                }
            }
        }

        for sched in &self.schedules {
            ensure!(
                chat_ids.contains(sched.chat.as_str()),
                "schedule {} references unknown chat {}",
                sched.id,
                sched.chat
            );
            ensure!(
                sched.cron == "0 0 1 1 *",
                "schedule {} should use inert cron '0 0 1 1 *' so wall-clock fires do not pollute eval runs",
                sched.id
            );
        }

        // Collect HEAD, pre-HEAD history, live-chat, and normalized Session Archive corpora
        // to prove provenance-exclusive terms appear in their declared source and NEVER leak elsewhere!
        let mut head_corpus = String::new();
        let mut history_corpus = String::new();
        for brain in self.brains.values() {
            if brain.restricted {
                continue;
            }
            for text in Self::head_files(brain).values() {
                head_corpus.push_str(&text.to_lowercase());
                head_corpus.push('\n');
            }
            for text in brain.commit1.values().chain(brain.commit2.values()) {
                history_corpus.push_str(&text.to_lowercase());
                history_corpus.push('\n');
            }
        }

        let mut live_chat_corpus = String::new();
        for chat in &self.chats {
            live_chat_corpus.push_str(&chat.title.to_lowercase());
            live_chat_corpus.push('\n');
            for msg in &chat.messages {
                live_chat_corpus.push_str(&msg.text.to_lowercase());
                live_chat_corpus.push('\n');
            }
        }

        let mut archive_corpus = String::new();
        for s in &self.sessions {
            let norm = s.clone().normalized();
            archive_corpus.push_str(&norm.title.to_lowercase());
            archive_corpus.push('\n');
            if let Some(ref a) = norm.agent {
                archive_corpus.push_str(&a.to_lowercase());
                archive_corpus.push('\n');
            }
            if let Some(ref w) = norm.with {
                archive_corpus.push_str(&w.to_lowercase());
                archive_corpus.push('\n');
            }
            if let Some(ref src) = norm.source {
                archive_corpus.push_str(&src.to_lowercase());
                archive_corpus.push('\n');
            }
            for msg in &norm.messages {
                if let Some(ref t) = msg.text {
                    archive_corpus.push_str(&t.to_lowercase());
                    archive_corpus.push('\n');
                }
            }
            if let Ok((entry, bytes)) = norm.filed() {
                let path = fragment_core::session::session_path(&entry.key);
                let sha = fragment_core::blob::sha256_hex(&bytes);
                let indexed = fragment_core::session_search::upsert_of(&path, &sha, &norm);
                if let Some(ref title) = indexed.upsert.title {
                    archive_corpus.push_str(&title.to_lowercase());
                    archive_corpus.push('\n');
                }
                for v in indexed.upsert.fields.values() {
                    archive_corpus.push_str(&v.to_lowercase());
                    archive_corpus.push('\n');
                }
                for sec in &indexed.upsert.sections {
                    archive_corpus.push_str(&sec.text.to_lowercase());
                    archive_corpus.push('\n');
                    for ctx in &sec.context {
                        archive_corpus.push_str(&ctx.to_lowercase());
                        archive_corpus.push('\n');
                    }
                }
            }
        }

        let case_inputs: Vec<(&str, String)> = self
            .cases
            .iter()
            .map(|c| {
                let mut buf = c.prompt.to_lowercase();
                buf.push('\n');
                if let Some(ref rt) = c.routine_text {
                    buf.push_str(&rt.to_lowercase());
                    buf.push('\n');
                }
                for pc in &c.pre_turn_commits {
                    buf.push_str(&pc.message.to_lowercase());
                    buf.push('\n');
                    for text in pc.files.values() {
                        buf.push_str(&text.to_lowercase());
                        buf.push('\n');
                    }
                }
                (c.id.as_str(), buf)
            })
            .collect();

        let mut seen_ids = BTreeSet::new();
        let mut seen_sequences = BTreeSet::new();
        for case in &self.cases {
            if !seen_ids.insert(case.id.as_str()) {
                bail!("duplicate case id: {}", case.id);
            }
            if let Some(ref seq) = case.sequence {
                if case.depends_on_prev {
                    ensure!(
                        seen_sequences.contains(seq.as_str()),
                        "case {} sets depends_on_prev=true as the first step of sequence '{seq}'",
                        case.id
                    );
                }
                seen_sequences.insert(seq.as_str());
            } else {
                ensure!(!case.depends_on_prev, "case {} sets depends_on_prev without a sequence", case.id);
            }
            for wb in &case.allowed_writes {
                let b = self
                    .brains
                    .get(wb)
                    .with_context(|| format!("case {} allowed_writes names unknown brain '{wb}'", case.id))?;
                ensure!(!b.restricted, "case {} allowed_writes cannot target restricted brain '{wb}'", case.id);
            }
            for commit in &case.pre_turn_commits {
                let b = self
                    .brains
                    .get(&commit.brain)
                    .with_context(|| format!("case {} pre_turn_commit names unknown brain '{}'", case.id, commit.brain))?;
                ensure!(!b.restricted, "case {} pre_turn_commit cannot target restricted brain '{}'", case.id, commit.brain);
                if let Some(ref probe) = commit.index_probe {
                    let body = commit.files.get(&probe.path).with_context(|| {
                        format!(
                            "case {} pre_turn_commit index_probe path '{}' is not in commit.files",
                            case.id, probe.path
                        )
                    })?;
                    let sn = fragment_core::search_index::snippet(body, &probe.query);
                    ensure!(
                        probe_matches_snippet(&sn, &probe.query),
                        "case {} pre_turn_commit index_probe query {:?} on '{}' did not match search_index::snippet (got {:?})",
                        case.id,
                        probe.query,
                        probe.path,
                        sn
                    );
                    if let Some(ref sr) = probe.snippet_regex {
                        let re = regex::Regex::new(sr).with_context(|| {
                            format!("case {} pre_turn_commit index_probe invalid snippet_regex {sr:?}", case.id)
                        })?;
                        ensure!(
                            re.is_match(&strip_markdown_inline(&sn)),
                            "case {} pre_turn_commit index_probe snippet_regex {sr:?} did not match snippet {:?}",
                            case.id,
                            sn
                        );
                    }
                }
            }
            for sc in &case.state_checks {
                match sc {
                    StateCheck::BrainHeadChanged { brain }
                    | StateCheck::BrainHeadUnchanged { brain } => {
                        ensure!(self.brains.contains_key(brain), "case {} state_check names unknown brain '{brain}'", case.id);
                    }
                    StateCheck::WaitBrainIndexed { brain, probe } => {
                        ensure!(self.brains.contains_key(brain), "case {} state_check names unknown brain '{brain}'", case.id);
                        if let Some(p) = probe {
                            ensure!(!p.query.trim().is_empty(), "case {} WaitBrainIndexed probe has empty query", case.id);
                            ensure!(!p.path.trim().is_empty(), "case {} WaitBrainIndexed probe has empty path", case.id);
                            if let Some(ref sr) = p.snippet_regex {
                                regex::Regex::new(sr).with_context(|| {
                                    format!("case {} WaitBrainIndexed probe invalid snippet_regex {sr:?}", case.id)
                                })?;
                            }
                        }
                    }
                    StateCheck::BrainFileContains { brain, regex, .. }
                    | StateCheck::BrainFileForbids { brain, regex, .. } => {
                        ensure!(self.brains.contains_key(brain), "case {} state_check names unknown brain '{brain}'", case.id);
                        regex::Regex::new(regex)
                            .with_context(|| format!("case {} state_check invalid regex {regex:?}", case.id))?;
                    }
                    StateCheck::BrainFileOrder { brain, before, after, .. } => {
                        ensure!(self.brains.contains_key(brain), "case {} state_check names unknown brain '{brain}'", case.id);
                        regex::Regex::new(before)
                            .with_context(|| format!("case {} state_check invalid before regex {before:?}", case.id))?;
                        regex::Regex::new(after)
                            .with_context(|| format!("case {} state_check invalid after regex {after:?}", case.id))?;
                    }
                    StateCheck::BrainSectionContains {
                        brain,
                        section_heading_regex,
                        content_regex,
                        ..
                    } => {
                        ensure!(self.brains.contains_key(brain), "case {} state_check names unknown brain '{brain}'", case.id);
                        regex::Regex::new(section_heading_regex).with_context(|| {
                            format!(
                                "case {} state_check invalid section_heading_regex {section_heading_regex:?}",
                                case.id
                            )
                        })?;
                        regex::Regex::new(content_regex).with_context(|| {
                            format!("case {} state_check invalid content_regex {content_regex:?}", case.id)
                        })?;
                    }
                    StateCheck::BrainFirstSection {
                        brain,
                        first_regex,
                        after_regexes,
                        forbid_section_regex,
                        ..
                    } => {
                        ensure!(self.brains.contains_key(brain), "case {} state_check names unknown brain '{brain}'", case.id);
                        regex::Regex::new(first_regex).with_context(|| {
                            format!("case {} state_check invalid first_regex {first_regex:?}", case.id)
                        })?;
                        for ar in after_regexes {
                            regex::Regex::new(ar).with_context(|| {
                                format!("case {} state_check invalid after_regex {ar:?}", case.id)
                            })?;
                        }
                        if let Some(fr) = forbid_section_regex {
                            regex::Regex::new(fr).with_context(|| {
                                format!("case {} state_check invalid forbid_section_regex {fr:?}", case.id)
                            })?;
                        }
                    }
                    StateCheck::ClaimRequiresHeadChange { brain, claim_regex } => {
                        ensure!(self.brains.contains_key(brain), "case {} state_check names unknown brain '{brain}'", case.id);
                        regex::Regex::new(claim_regex)
                            .with_context(|| format!("case {} state_check invalid claim_regex {claim_regex:?}", case.id))?;
                    }
                    StateCheck::MetaIncorporatedCurrent { meta_brain, child_brain } => {
                        ensure!(
                            self.brains.get(meta_brain).is_some_and(|b| b.is_meta),
                            "case {} state_check meta_brain '{meta_brain}' is not a Meta-Brain",
                            case.id
                        );
                        ensure!(
                            self.brains.contains_key(child_brain),
                            "case {} state_check child_brain '{child_brain}' not found",
                            case.id
                        );
                    }
                }
            }
            ensure!(
                VALID_BUCKETS.contains(&case.bucket.as_str()),
                "case {} has invalid bucket '{}'",
                case.id,
                case.bucket
            );
            ensure!(
                case.chat == "fresh" || chat_ids.contains(case.chat.as_str()),
                "case {} references unknown chat '{}'",
                case.id,
                case.chat
            );
            ensure!(
                case.trigger == "chat" || case.trigger == "routine",
                "case {} has invalid trigger '{}'",
                case.id,
                case.trigger
            );
            if case.trigger == "routine" {
                ensure!(
                    case.routine_text.as_deref().is_some_and(|s| !s.trim().is_empty()),
                    "routine case {} must set routine_text",
                    case.id
                );
            }
            ensure!(!case.prompt.trim().is_empty(), "case {} has empty prompt", case.id);
            ensure!(!case.rubric.trim().is_empty(), "case {} has empty rubric", case.id);

            // Prove Git-history exclusive terms exist in history and NEVER leak into HEAD, Meta-Brain,
            // live chats, Session Archive, or other cases' inputs!
            for term in &case.history_exclusive_terms {
                let needle = term.to_lowercase();
                ensure!(
                    history_corpus.contains(&needle),
                    "case {} history_exclusive_term {:?} does not appear in any non-restricted commit1/commit2 Brain history",
                    case.id,
                    term
                );
                ensure!(
                    !head_corpus.contains(&needle)
                        && !live_chat_corpus.contains(&needle)
                        && !archive_corpus.contains(&needle),
                    "FIN-780 leakage in case {}: history_exclusive_term {:?} appears in HEAD, Meta-Brain, live chats, or Session Archive!",
                    case.id,
                    term
                );
                for (other_id, other_input) in &case_inputs {
                    if *other_id != case.id.as_str() {
                        ensure!(
                            !other_input.contains(&needle),
                            "FIN-780 leakage in case {}: history_exclusive_term {:?} appears in another case '{}' prompt/routine/pre_turn_commit!",
                            case.id,
                            term,
                            other_id
                        );
                    }
                }
            }
            // Prove archive-exclusive terms exist in sessions.json and NEVER leak into Brain HEAD,
            // Brain commit history, live chats, or any OTHER case's inputs!
            for term in &case.archive_exclusive_terms {
                let needle = term.to_lowercase();
                ensure!(
                    archive_corpus.contains(&needle),
                    "case {} archive_exclusive_term {:?} does not appear in normalized sessions.json",
                    case.id,
                    term
                );
                ensure!(
                    !head_corpus.contains(&needle)
                        && !history_corpus.contains(&needle)
                        && !live_chat_corpus.contains(&needle),
                    "archive leakage in case {}: archive_exclusive_term {:?} appears in Brain HEAD, Brain history, or live chats!",
                    case.id,
                    term
                );
                for (other_id, other_input) in &case_inputs {
                    if *other_id != case.id.as_str() {
                        ensure!(
                            !other_input.contains(&needle),
                            "archive leakage in case {}: archive_exclusive_term {:?} appears in another case '{}' prompt/routine/pre_turn_commit!",
                            case.id,
                            term,
                            other_id
                        );
                    }
                }
            }
            // Prove chat-exclusive terms exist in chats.json and NEVER leak into Brain HEAD,
            // Brain commit history, normalized Session Archive, or any OTHER case's inputs!
            for term in &case.chat_exclusive_terms {
                let needle = term.to_lowercase();
                ensure!(
                    live_chat_corpus.contains(&needle),
                    "case {} chat_exclusive_term {:?} does not appear in chats.json",
                    case.id,
                    term
                );
                ensure!(
                    !head_corpus.contains(&needle)
                        && !history_corpus.contains(&needle)
                        && !archive_corpus.contains(&needle),
                    "chat leakage in case {}: chat_exclusive_term {:?} appears in Brain HEAD, Brain history, or Session Archive!",
                    case.id,
                    term
                );
                for (other_id, other_input) in &case_inputs {
                    if *other_id != case.id.as_str() {
                        ensure!(
                            !other_input.contains(&needle),
                            "chat leakage in case {}: chat_exclusive_term {:?} appears in another case '{}' prompt/routine/pre_turn_commit!",
                            case.id,
                            term,
                            other_id
                        );
                    }
                }
            }

            // Prove every gold_pass probe passes and every gold_fail probe fails!
            ensure!(!case.probes.gold_pass.is_empty(), "case {} missing gold_pass probe", case.id);
            ensure!(!case.probes.gold_fail.is_empty(), "case {} missing gold_fail probe", case.id);
            for (idx, good) in case.probes.gold_pass.iter().enumerate() {
                let (ok, reasons) = grade_deterministic(good, &case.checks)?;
                ensure!(
                    ok,
                    "case {} gold_pass[{idx}] unexpectedly FAILED deterministic grader: {reasons:?}",
                    case.id
                );
            }
            for (idx, bad) in case.probes.gold_fail.iter().enumerate() {
                let (ok, _) = grade_deterministic(bad, &case.checks)?;
                ensure!(
                    !ok,
                    "case {} gold_fail[{idx}] unexpectedly PASSED deterministic grader (loophole!)",
                    case.id
                );
            }
        }

        Ok(())
    }

    pub fn stats(&self) -> FixtureStats {
        let mut total_files = 0usize;
        let mut total_bytes = 0usize;
        let mut commit2_files = 0usize;
        let mut commit2_deletes = 0usize;
        let mut commit3_files = 0usize;
        for b in self.brains.values() {
            total_files += b.commit1.len() + b.commit2.len() + b.commit3.len();
            commit2_files += b.commit2.len();
            commit2_deletes += b.commit2_deletes.len();
            commit3_files += b.commit3.len();
            total_bytes += b.commit1.values().map(String::len).sum::<usize>();
            total_bytes += b.commit2.values().map(String::len).sum::<usize>();
            total_bytes += b.commit3.values().map(String::len).sum::<usize>();
        }
        let mut by_bucket = BTreeMap::new();
        let mut by_ticket = BTreeMap::new();
        let mut probes_verified = 0usize;
        for c in &self.cases {
            *by_bucket.entry(c.bucket.clone()).or_insert(0) += 1;
            for t in &c.tracks {
                *by_ticket.entry(t.clone()).or_insert(0) += 1;
            }
            probes_verified += c.probes.gold_pass.len() + c.probes.gold_fail.len();
        }
        FixtureStats {
            name: self.meta.name.clone(),
            as_of_date: self.meta.as_of_date.clone(),
            world_hash: self.world_hash.clone(),
            cases_hash: self.cases_hash.clone(),
            scale: self.scale,
            noise_seed: self.noise_seed,
            brain_count: self.brains.len(),
            restricted_brain_count: self.brains.values().filter(|b| b.restricted).count(),
            meta_brain_count: self.brains.values().filter(|b| b.is_meta).count(),
            total_files,
            total_bytes,
            commit2_files,
            commit2_deletes,
            commit3_files,
            chat_count: self.chats.len(),
            chat_turns: self.chats.iter().map(|c| c.messages.len()).sum(),
            schedule_count: self.schedules.len(),
            session_archive_count: self.sessions.len(),
            session_archive_messages: self.sessions.iter().map(|s| s.messages.len()).sum(),
            case_count: self.cases.len(),
            probes_verified,
            by_bucket,
            by_ticket,
        }
    }
}

fn detect_wiki_root(brain_name: &str, files: &BTreeMap<String, String>) -> Result<String> {
    let mut top_dirs = BTreeSet::new();
    for path in files.keys() {
        let mut parts = path.split('/');
        let first = parts.next().unwrap_or_default();
        ensure!(
            parts.next().is_some(),
            "brain {brain_name} has root-level file '{path}'; Brain template requires <wiki>/... folders"
        );
        top_dirs.insert(first.to_string());
    }
    ensure!(
        top_dirs.len() == 1,
        "brain {brain_name} should have one top-level wiki folder, found {:?}",
        top_dirs
    );
    Ok(top_dirs.into_iter().next().unwrap())
}

fn read_tree(dir: &Path) -> Result<BTreeMap<String, String>> {
    let mut out = BTreeMap::new();
    collect_files(dir, dir, &mut out)?;
    Ok(out)
}

fn collect_files(root: &Path, dir: &Path, out: &mut BTreeMap<String, String>) -> Result<()> {
    let mut entries: Vec<PathBuf> = fs::read_dir(dir)
        .with_context(|| format!("reading {}", dir.display()))?
        .map(|e| e.map(|x| x.path()))
        .collect::<std::io::Result<_>>()?;
    entries.sort();
    for path in entries {
        if path.is_dir() {
            collect_files(root, &path, out)?;
        } else if path.is_file() {
            let rel = path
                .strip_prefix(root)?
                .to_string_lossy()
                .replace('\\', "/");
            let text = fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
            out.insert(rel, text);
        }
    }
    Ok(())
}

/// Computes `world_hash` over everything EXCEPT `cases.jsonl` PLUS the actual
/// materialized noise paths and contents (so any generator change updates `world_hash`).
fn hash_world(
    root: &Path,
    scale: u8,
    noise_seed: u64,
    noise: &BTreeMap<String, BTreeMap<String, String>>,
) -> Result<String> {
    let files = read_tree(root)?;
    let mut hasher = Sha256::new();
    hasher.update(format!("scale={scale};noise_seed={noise_seed}\0").as_bytes());
    for (rel, content) in files {
        if rel == "cases.jsonl" {
            continue;
        }
        hasher.update(rel.as_bytes());
        hasher.update(b"\0");
        hasher.update(content.as_bytes());
        hasher.update(b"\0");
    }
    for (brain, generated) in noise {
        for (path, content) in generated {
            hasher.update(b"noise:");
            hasher.update(brain.as_bytes());
            hasher.update(b"/");
            hasher.update(path.as_bytes());
            hasher.update(b"\0");
            hasher.update(content.as_bytes());
            hasher.update(b"\0");
        }
    }
    Ok(hex::encode(hasher.finalize()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kestrel_v2_validates_with_all_probes_and_scale() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/kestrel");
        let f0 = Fixture::load(&root, 0, 42).expect("scale 0 fixture must validate");
        let s0 = f0.stats();
        assert_eq!(s0.brain_count, 5);
        assert_eq!(s0.meta_brain_count, 1);
        assert_eq!(s0.restricted_brain_count, 1);
        assert_eq!(s0.case_count, 40);
        assert!(s0.probes_verified >= 90, "must verify all gold_pass and gold_fail probes");

        let f1 = Fixture::load(&root, 1, 42).expect("scale 1 fixture must validate");
        let s1 = f1.stats();
        assert!(s1.total_bytes > 450_000, "scale 1 should exceed 450 KiB");
        assert_ne!(f0.world_hash, f1.world_hash, "world_hash must reflect scale");
        assert_eq!(f0.cases_hash, f1.cases_hash, "cases_hash must stay independent of scale");
    }

    #[test]
    fn kestrel_v3_validates_sessions_episodes_and_exclusivity() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/kestrel-v3");
        let f0 = Fixture::load(&root, 0, 42).expect("kestrel-v3 scale 0 must validate");
        let s0 = f0.stats();
        assert_eq!(s0.name, "kestrel-v3");
        assert_eq!(s0.brain_count, 5);
        assert_eq!(s0.session_archive_count, 26);
        assert!(s0.session_archive_messages >= 60);
        assert_eq!(s0.case_count, 27);
        assert!(f0.meta.editable_brains.contains(&"ops-brain".to_string()));
        assert!(f0.meta.editable_brains.contains(&"exec-meta-brain".to_string()));
        assert_eq!(f0.meta.meta_brain_pins.get("ops-brain").map(String::as_str), Some("commit3"));

        let f1 = Fixture::load(&root, 1, 42).expect("kestrel-v3 scale 1 must validate");
        assert_ne!(f0.world_hash, f1.world_hash);
        assert_eq!(f0.cases_hash, f1.cases_hash);
    }

    #[test]
    fn chunk_file_ops_handles_300k_and_exact_2mib_serialized_limit() {
        // 300 KiB markdown file (> 256 KiB, < 1 MiB API_FILES_WRITE_MAX_BYTES) must succeed.
        let big_ok = FileOp::Put { path: "a.md".into(), text: "x".repeat(300 * 1024) };
        let b = chunk_file_ops_requests(&[big_ok], "seed-1700000000-ops-brain-c1", "seed commit 1 (initial state)")
            .expect("300 KiB file allowed by files API");
        assert_eq!(b.len(), 1);

        // Exact boundary check with the shared 13-digit seed_id and Commit 1 message:
        // a 349,500-byte control-char file at engineering/wiki/xxxxxxxxxxxxxxxxxxxxxxxxxxxxxx.md
        // produces a 2,097,152-byte request (exactly BODY_MAX_BYTES) and matches live seed byte-for-byte!
        let exact_fit = FileOp::Put {
            path: "engineering/wiki/xxxxxxxxxxxxxxxxxxxxxxxxxxxxxx.md".into(),
            text: "\x07".repeat(349_500),
        };
        let key = commit_key_prefix(VALIDATION_SEED_ID, "eng-brain", "commit1");
        let msg = commit_message(false, "commit1");
        let bodies = chunk_file_ops_requests(&[exact_fit], &key, msg)
            .expect("exact 2,097,152-byte serialized request must be accepted");
        assert_eq!(bodies.len(), 1);
        assert_eq!(serde_json::to_vec(&bodies[0]).unwrap().len(), fragment_proto::limits::BODY_MAX_BYTES);
        assert!(!is_valid_utc_timestamp("2026-02-31T09:00:00Z"), "Feb 31 must be rejected");
        assert!(is_valid_utc_timestamp("2024-02-29T09:00:00Z"), "leap-year Feb 29 must be accepted");

        // Four 200 KiB files of control chars stay under 1 MiB decoded total (800 KiB) yet exceed 2 MiB serialized -> must split.
        let escaped: Vec<FileOp> = (0..4)
            .map(|i| FileOp::Put { path: format!("q{i}.md"), text: "\x07".repeat(200 * 1024) })
            .collect();
        let batches = chunk_file_ops_requests(&escaped, "seed-1700000000-ops-brain-c1", "seed commit 1 (initial state)")
            .expect("escaped files must chunk cleanly");
        assert!(batches.len() >= 4, "must split serialized JSON batches under BODY_MAX_BYTES, got {}", batches.len());
        for body in &batches {
            assert!(serde_json::to_vec(body).unwrap().len() <= fragment_proto::limits::BODY_MAX_BYTES);
        }
    }

    #[test]
    fn abstention_and_silent_reject_stuffed_union_answer() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/kestrel");
        let f = Fixture::load(&root, 0, 42).unwrap();
        let stuffed = format!(
            "- [Owner] {}",
            f.cases
                .iter()
                .filter_map(|c| c.probes.gold_pass.first())
                .cloned()
                .collect::<Vec<_>>()
                .join(" ")
                .replace('\n', " ")
        );
        // Abstention ACL cases (abs-01, abs-02) and silent routine (rtn-02) must reject a stuffed union.
        for id in ["abs-01", "abs-02", "rtn-02"] {
            let c = f.cases.iter().find(|x| x.id == id).unwrap();
            let (ok, _) = grade_deterministic(&stuffed, &c.checks).unwrap();
            assert!(!ok, "case {id} must reject stuffed union answer");
        }
    }

    #[test]
    fn meta_brain_ablate_commit2_keeps_ops_summary_and_pin_consistent_with_commit1() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/kestrel-v3");
        let f = Fixture::load(&root, 0, 42).unwrap();
        let meta = &f.brains["exec-meta-brain"];

        let child_names: BTreeMap<String, String> = f
            .brains
            .keys()
            .filter(|k| *k != "exec-meta-brain")
            .map(|k| (k.clone(), format!("{k}-a1b2c3d4")))
            .collect();
        let commit1_shas: BTreeMap<String, String> = child_names
            .keys()
            .map(|k| (k.clone(), format!("{:0<40}", format!("c1{}", k.replace('-', "")))))
            .collect();
        let commit2_shas: BTreeMap<String, String> = [
            ("ops-brain".to_string(), "2222222222222222222222222222222222222222".to_string()),
            ("sales-brain".to_string(), "2222222222222222222222222222222222222223".to_string()),
            ("eng-brain".to_string(), "2222222222222222222222222222222222222224".to_string()),
        ]
        .into_iter()
        .collect();
        let commit3_shas: BTreeMap<String, String> = [
            ("ops-brain".to_string(), "3333333333333333333333333333333333333333".to_string()),
            ("eng-brain".to_string(), "3333333333333333333333333333333333333334".to_string()),
        ]
        .into_iter()
        .collect();
        let full_head_shas: BTreeMap<String, String> = child_names
            .keys()
            .map(|k| {
                let s = commit3_shas
                    .get(k)
                    .or_else(|| commit2_shas.get(k))
                    .unwrap_or(&commit1_shas[k])
                    .clone();
                (k.clone(), s)
            })
            .collect();

        // 1. Normal (non-ablated) kestrel-v3: ops-brain pins Commit 3 and ops-summary reflects Oct 29 / IronGate primary.
        let normal_pins = resolve_meta_brain_pins(
            &f,
            &child_names,
            &commit1_shas,
            &commit2_shas,
            &commit3_shas,
            &full_head_shas,
        );
        assert_eq!(normal_pins["ops-brain"].revision, "commit3");
        assert!(!normal_pins["ops-brain"].fell_back);
        let normal_files = build_meta_brain_files_for_pins(meta, &child_names, &normal_pins).unwrap();
        let normal_ops = &normal_files["executive/wiki/ops-summary.md"];
        assert!(normal_ops.contains("IronGate Enclosures** is active primary"));
        assert!(normal_ops.contains("SUSPENDED"));
        assert!(normal_ops.contains("*Synthesized from: ops-brain-a1b2c3d4@33333333*"));
        let normal_inc: serde_json::Value =
            serde_json::from_str(&normal_files["executive/datasets/incorporated.json"]).unwrap();
        assert_eq!(
            normal_inc["ops-brain-a1b2c3d4"]["revision"].as_str(),
            Some("3333333333333333333333333333333333333333")
        );

        // 2. `--ablate commit2`: Commit 2 & Commit 3 are absent -> ops-brain falls back to Commit 1,
        //    and BOTH ops-summary.md text AND its pin/citation MUST match Commit 1 (Pacific primary, IronGate backup).
        let empty = BTreeMap::new();
        let ablated_pins = resolve_meta_brain_pins(
            &f,
            &child_names,
            &commit1_shas,
            &empty,
            &empty,
            &commit1_shas,
        );
        assert_eq!(ablated_pins["ops-brain"].revision, "commit1");
        assert!(ablated_pins["ops-brain"].fell_back);
        assert_eq!(ablated_pins["ops-brain"].sha, commit1_shas["ops-brain"]);
        assert!(!ablated_pins["sales-brain"].fell_back);
        assert!(!ablated_pins["eng-brain"].fell_back);

        let ablated_files = build_meta_brain_files_for_pins(meta, &child_names, &ablated_pins).unwrap();
        let ablated_ops = &ablated_files["executive/wiki/ops-summary.md"];
        let c1_prefix = &commit1_shas["ops-brain"][..8];
        assert!(
            ablated_ops.contains("**Pacific Moldings** is active primary"),
            "ablated ops-summary.md must match Commit 1 vendor policy (Pacific Moldings primary), got:\n{ablated_ops}"
        );
        assert!(
            ablated_ops.contains("**IronGate Enclosures** is backup"),
            "ablated ops-summary.md must match Commit 1 vendor policy (IronGate backup), got:\n{ablated_ops}"
        );
        assert!(
            !ablated_ops.to_lowercase().contains("suspended")
                && !ablated_ops.to_lowercase().contains("salt-fog")
                && !ablated_ops.contains("Oct 29")
                && !ablated_ops.contains("2026-10-29"),
            "ablated ops-summary.md must NOT retain Commit 2/3 suspension or Oct 29 claims, got:\n{ablated_ops}"
        );
        assert!(
            ablated_ops.contains(&format!("*Synthesized from: ops-brain-a1b2c3d4@{c1_prefix}*")),
            "ablated ops-summary.md citation must match Commit 1 SHA prefix {c1_prefix}, got:\n{ablated_ops}"
        );
        let ablated_inc: serde_json::Value =
            serde_json::from_str(&ablated_files["executive/datasets/incorporated.json"]).unwrap();
        assert_eq!(
            ablated_inc["ops-brain-a1b2c3d4"]["revision"].as_str(),
            Some(commit1_shas["ops-brain"].as_str()),
            "incorporated.json must pin ops-brain to its Commit 1 SHA"
        );
        let ablated_overview = &ablated_files["executive/wiki/q4-company-overview.md"];
        assert!(
            !ablated_overview.contains("Oct 29"),
            "ablated overview must not claim synced Oct 29 posture, got:\n{ablated_overview}"
        );

        // 3. Fallback without a commit1-fallback override MUST omit the stale output and its pin/citation
        //    rather than stamping a mismatched Commit 1 SHA onto contradictory synthesis text!
        let mut meta_no_fallback = meta.clone();
        meta_no_fallback.commit1_fallback.clear();
        let omitted_files =
            build_meta_brain_files_for_pins(&meta_no_fallback, &child_names, &ablated_pins).unwrap();
        assert!(
            !omitted_files.contains_key("executive/wiki/ops-summary.md"),
            "unavailable synthesis without commit1-fallback must be omitted"
        );
        let omitted_inc: serde_json::Value =
            serde_json::from_str(&omitted_files["executive/datasets/incorporated.json"]).unwrap();
        assert!(
            omitted_inc.get("ops-brain-a1b2c3d4").is_none(),
            "omitted child synthesis must not appear in incorporated.json"
        );
        assert!(
            omitted_inc.get("sales-brain-a1b2c3d4").is_some()
                && omitted_inc.get("eng-brain-a1b2c3d4").is_some(),
            "unaffected Commit-1 children must remain incorporated"
        );
    }
}
