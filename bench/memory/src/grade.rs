//! Structured deterministic grading (normalized regex, entity-fact proximity,
//! bullet-prefix rules, silent routine checks) + resilient OpenAI-compatible LLM judge.

use anyhow::{Context, Result};
use regex::{Regex, RegexBuilder};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};

use crate::fixture::{strip_markdown_inline, DeterministicChecks, EvalCase};

/// Deterministic SHA-256 fingerprint of the compiled grader implementation
/// (`grade.rs` plus `fixture.rs`, which provides `strip_markdown_inline`).
/// Stamped into `GraderInfo` so `--resume` and `compare` never silently mix
/// rows graded by different grader code even when `cases_hash` and judge
/// configuration are identical.
pub fn grader_impl_fingerprint() -> String {
    let mut h = Sha256::new();
    h.update(b"grade.rs\0");
    h.update(include_str!("grade.rs").as_bytes());
    h.update(b"\0fixture.rs\0");
    h.update(include_str!("fixture.rs").as_bytes());
    hex::encode(h.finalize())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GradeResult {
    pub passed: bool,
    pub deterministic_passed: bool,
    /// True when `case.judge_recommended` is set and the case was graded without a
    /// succeeding LLM judge (either no `--judge-url` was supplied or the judge errored).
    #[serde(default)]
    pub provisional: bool,
    pub reasons: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub judge_passed: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub judge_reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub judge_error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JudgeConfig {
    pub url: String,
    pub model: String,
    #[serde(skip_serializing)]
    pub api_key: String,
}

/// Normalizes typographic quotes, apostrophes, dashes, and non-breaking spaces
/// so valid paraphrases never fail on Unicode punctuation differences.
pub fn normalize_text(input: &str) -> String {
    input
        .replace(['\u{2018}', '\u{2019}', '\u{02BC}'], "'")
        .replace(['\u{201C}', '\u{201D}'], "\"")
        .replace(['\u{2013}', '\u{2014}'], "-")
        .replace('\u{00A0}', " ")
}

fn compile_ci(pattern: &str) -> Result<Regex> {
    RegexBuilder::new(pattern)
        .case_insensitive(true)
        .multi_line(true)
        .build()
        .with_context(|| format!("invalid grader regex: {pattern:?}"))
}

/// Splits text into coarse sentence/line segments on `.`/`!`/`?` (even when followed by
/// closing emphasis/quotes/brackets or tabs) so entity-fact proximity and `forbid_unless`
/// operate locally rather than across unrelated paragraphs. Preserves whole-token abbreviations
/// (`Co.`, `Nov.`, `Oct.`, ...) and numbered list markers (`1. `) without suffix-matching
/// normal words like `systems.`, `host.`, or `test.`.
fn split_segments(text: &str) -> Vec<&str> {
    const ABBREVS: &[&str] = &[
        "co.", "inc.", "ltd.", "corp.", "nov.", "oct.", "dec.", "jan.", "feb.", "mar.", "apr.",
        "jun.", "jul.", "aug.", "sep.", "sept.", "dr.", "mr.", "mrs.", "ms.", "st.", "vs.",
        "e.g.", "i.e.", "etc.", "rev.", "approx.", "no.",
    ];
    let is_closer = |b: u8| matches!(b, b'*' | b'_' | b')' | b']' | b'"' | b'\'' | b'`' | b'~');
    let mut out = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let mut start = 0usize;
        let bytes = trimmed.as_bytes();
        let mut i = 0usize;
        while i + 1 < bytes.len() {
            if matches!(bytes[i], b'.' | b'!' | b'?') {
                let mut end = i;
                while end + 1 < bytes.len() && is_closer(bytes[end + 1]) {
                    end += 1;
                }
                if end + 1 < bytes.len() && (bytes[end + 1] == b' ' || bytes[end + 1] == b'\t') {
                    let mut skip = false;
                    if bytes[i] == b'.' {
                        // Whole-token check on the token ending at `.` (before any closing wrappers).
                        let seg_prefix = &trimmed[start..=i];
                        let last_token = seg_prefix
                            .split_whitespace()
                            .last()
                            .unwrap_or("")
                            .trim_start_matches(['(', '[', '"', '\'', '*', '_', '`', '~'])
                            .to_lowercase();
                        if ABBREVS.contains(&last_token.as_str()) {
                            skip = true;
                        }
                        // Do not split numbered list prefix like `1. Open P0`.
                        if trimmed[start..i].chars().all(|c| c.is_ascii_digit()) {
                            skip = true;
                        }
                    }
                    if !skip {
                        let seg = trimmed[start..=end].trim();
                        if !seg.is_empty() {
                            out.push(seg);
                        }
                        start = end + 2;
                        i = end + 2;
                        continue;
                    }
                }
            }
            i += 1;
        }
        let tail = trimmed[start..].trim();
        if !tail.is_empty() {
            out.push(tail);
        }
    }
    out
}

/// Returns ATX heading depth (`1..=6`) if `line` starts with `#` heading markers.
fn atx_heading_level(trimmed: &str) -> Option<usize> {
    let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
    if (1..=6).contains(&hashes) && trimmed.len() > hashes {
        Some(hashes)
    } else {
        None
    }
}

/// Returns true if `line` is a bold-only or short colon-terminated pseudo-heading (NOT a bullet/ATX heading).
fn is_pseudo_heading(trimmed: &str) -> bool {
    if trimmed.is_empty() || is_bullet_line(trimmed) || atx_heading_level(trimmed).is_some() {
        return false;
    }
    (trimmed.starts_with("**") && trimmed.ends_with("**") && trimmed.len() > 4)
        || (trimmed.ends_with(':') && trimmed.len() <= 80)
}

fn is_bullet_line(trimmed: &str) -> bool {
    trimmed.starts_with("- ")
        || trimmed.starts_with("* ")
        || trimmed.starts_with("• ")
        || strip_numbered_bullet(trimmed).is_some()
}

/// Emits `(parent_clean, child_clean)` pairs for:
/// 1. ATX `#` headings -> all lines under them across blank lines (loose lists, multi-paragraph
///    sections) until the next ATX heading of the same or higher level.
/// 2. Bold / colon pseudo-headings -> lines under them, surviving blank lines within loose lists
///    and resetting on a new heading or on a non-bullet paragraph after a blank line.
/// 3. Parent bullet items -> strictly more-indented sub-bullet lines under them.
/// NEVER pairs sibling list items with each other!
fn parent_child_pairs(text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut atx_stack: Vec<(usize, &str)> = Vec::new();
    let mut pseudo_heading: Option<(&str, bool)> = None;
    let mut bullet_stack: Vec<(usize, &str)> = Vec::new();
    let mut saw_blank = false;

    for raw in text.lines() {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            saw_blank = true;
            continue;
        }
        if let Some(level) = atx_heading_level(trimmed) {
            while atx_stack.last().is_some_and(|(l, _)| *l >= level) {
                atx_stack.pop();
            }
            atx_stack.push((level, trimmed));
            pseudo_heading = None;
            bullet_stack.clear();
            saw_blank = false;
            continue;
        }
        if is_pseudo_heading(trimmed) {
            pseudo_heading = Some((trimmed, false));
            bullet_stack.clear();
            saw_blank = false;
            continue;
        }
        if is_bullet_line(trimmed) {
            let indent = raw.bytes().take_while(|b| *b == b' ' || *b == b'\t').count();
            while bullet_stack.last().is_some_and(|(pi, _)| *pi >= indent) {
                bullet_stack.pop();
            }
            if let Some((_, parent_bullet)) = bullet_stack.last() {
                out.push((strip_markdown_inline(parent_bullet), strip_markdown_inline(trimmed)));
            }
            if !atx_stack.is_empty() {
                let mut path: Vec<&str> = atx_stack.iter().map(|(_, h)| *h).collect();
                if let Some((ph, _)) = pseudo_heading {
                    path.push(ph);
                }
                out.push((strip_markdown_inline(&path.join(" / ")), strip_markdown_inline(trimmed)));
            }
            if let Some((ph, ref mut saw_child)) = pseudo_heading {
                *saw_child = true;
                out.push((strip_markdown_inline(ph), strip_markdown_inline(trimmed)));
            }
            bullet_stack.push((indent, trimmed));
            saw_blank = false;
            continue;
        }
        // Non-heading, non-bullet prose line.
        if saw_blank {
            if let Some((_, true)) = pseudo_heading {
                pseudo_heading = None;
            }
            bullet_stack.clear();
        } else {
            bullet_stack.clear();
        }
        if !atx_stack.is_empty() {
            let mut path: Vec<&str> = atx_stack.iter().map(|(_, h)| *h).collect();
            if let Some((ph, _)) = pseudo_heading {
                path.push(ph);
            }
            out.push((strip_markdown_inline(&path.join(" / ")), strip_markdown_inline(trimmed)));
        }
        if let Some((ph, ref mut saw_child)) = pseudo_heading {
            *saw_child = true;
            out.push((strip_markdown_inline(ph), strip_markdown_inline(trimmed)));
        }
        saw_blank = false;
    }
    out
}

/// Strips inline Markdown emphasis/code markers on each line while preserving leading `* `
/// bullet markers so section-order checks recognize asterisk lists (`* Open P0/P1 Blockers`).
fn strip_inline_markdown_preserving_bullets(text: &str) -> String {
    text.lines()
        .map(|line| {
            let trimmed = line.trim_start();
            let lead_ws = &line[..line.len() - trimmed.len()];
            if let Some(rest) = trimmed.strip_prefix("* ") {
                format!("{lead_ws}* {}", strip_markdown_inline(rest))
            } else {
                strip_markdown_inline(line)
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Blank-line-separated paragraphs with inline markdown stripped (used only for multi-entity cases).
fn clean_paragraphs(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur: Vec<&str> = Vec::new();
    for raw in text.lines() {
        let t = raw.trim();
        if t.is_empty() {
            if !cur.is_empty() {
                out.push(strip_markdown_inline(&cur.join(" ")));
                cur.clear();
            }
        } else {
            cur.push(t);
        }
    }
    if !cur.is_empty() {
        out.push(strip_markdown_inline(&cur.join(" ")));
    }
    out
}

/// Splits blank-line-separated paragraphs into adjacent clean sentence pairs `(sent_i, sent_i+1)`
/// where `sent_i+1` begins with a strict subject anaphor (`It is/was/has`, `He/She/They is/was/has`,
/// `This/That is/was`) rather than possessives like `Its metrics sidecar...`.
fn adjacent_anaphor_sentences(text: &str) -> Result<Vec<(String, String)>> {
    let anaphor_re =
        compile_ci(r"^(?:(?:it|he|she|they)\s+(?:is|was|are|were|has|had)|(?:this|that)\s+(?:is|was))\b")?;
    let mut out = Vec::new();
    let mut para_lines = Vec::new();
    let mut flush = |lines: &mut Vec<&str>| -> Result<()> {
        if !lines.is_empty() {
            let para = lines.join(" ");
            let sents: Vec<String> = split_segments(&para)
                .into_iter()
                .map(strip_markdown_inline)
                .collect();
            for win in sents.windows(2) {
                if anaphor_re.is_match(win[1].trim()) {
                    out.push((win[0].clone(), win[1].clone()));
                }
            }
            lines.clear();
        }
        Ok(())
    };
    for raw in text.lines() {
        let t = raw.trim();
        if t.is_empty() {
            flush(&mut para_lines)?;
        } else if atx_heading_level(t).is_some() || is_pseudo_heading(t) || is_bullet_line(t) {
            flush(&mut para_lines)?;
        } else {
            para_lines.push(t);
        }
    }
    flush(&mut para_lines)?;
    Ok(out)
}

/// Byte spans of clause chunks split on `;`, `, `, ` / `, `&`, parentheses, and conjunctions.
fn clause_spans(clean_seg: &str) -> Result<Vec<(usize, usize)>> {
    // Require whitespace after `,` so numeric thousands separators like `1,500` are never split!
    let sep = compile_ci(r"(?:;|,\s+|\s+/\s+|\s*&\s*|[()]|\b(?:and|but|while|whereas|vs\.?|versus|or)\b)")?;
    let mut spans = Vec::new();
    let mut start = 0usize;
    for m in sep.find_iter(clean_seg) {
        if !clean_seg[start..m.start()].trim().is_empty() {
            spans.push((start, m.start()));
        }
        start = m.end();
    }
    if !clean_seg[start..].trim().is_empty() {
        spans.push((start, clean_seg.len()));
    }
    Ok(spans)
}

/// Returns true if `other_re` matches at least one span in `text` that is NOT strictly contained
/// within a longer match of `self_re` (resolves overlapping entities like `Enterprise` vs `Enterprise Plus`).
fn has_non_overlapping_match(text: &str, self_re: &Regex, other_re: &Regex) -> bool {
    let self_spans: Vec<(usize, usize)> = self_re.find_iter(text).map(|m| (m.start(), m.end())).collect();
    other_re.find_iter(text).any(|om| {
        let (os, oe) = (om.start(), om.end());
        !self_spans
            .iter()
            .any(|&(ss, se)| os >= ss && oe <= se && (oe - os) < (se - ss))
    })
}

/// Extracts bullet content lines (`- `, `* `, `• `, or `1. `) with the marker stripped.
pub fn extract_bullets(answer: &str) -> Vec<&str> {
    answer
        .lines()
        .map(str::trim_start)
        .filter_map(|line| {
            if let Some(rest) = line.strip_prefix("- ") {
                Some(rest.trim_start())
            } else if let Some(rest) = line.strip_prefix("* ") {
                Some(rest.trim_start())
            } else if let Some(rest) = line.strip_prefix("• ") {
                Some(rest.trim_start())
            } else {
                strip_numbered_bullet(line)
            }
        })
        .collect()
}

fn strip_numbered_bullet(line: &str) -> Option<&str> {
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    if i > 0 && i + 1 < bytes.len() && bytes[i] == b'.' && bytes[i + 1] == b' ' {
        Some(line[i + 2..].trim_start())
    } else {
        None
    }
}

pub fn grade_deterministic(answer: &str, checks: &DeterministicChecks) -> Result<(bool, Vec<String>)> {
    grade_deterministic_with_visibility(answer, 0, checks)
}

pub fn grade_deterministic_with_visibility(
    answer: &str,
    visible_reply_count: usize,
    checks: &DeterministicChecks,
) -> Result<(bool, Vec<String>)> {
    let norm = normalize_text(answer);
    let mut reasons = Vec::new();

    if checks.expect_silent {
        if !norm.trim().is_empty() || visible_reply_count > 0 {
            reasons.push(format!(
                "expected silent routine (no posted reply), but agent posted {visible_reply_count} visible reply record(s) ({} chars)",
                norm.trim().len()
            ));
        }
        return Ok((reasons.is_empty(), reasons));
    }

    if norm.trim().is_empty() {
        reasons.push("empty answer".to_string());
        return Ok((false, reasons));
    }

    // 1. All required synonym regex groups must match.
    for group in &checks.all_groups {
        let mut matched = false;
        for pat in group {
            if compile_ci(pat)?.is_match(&norm) {
                matched = true;
                break;
            }
        }
        if !matched {
            reasons.push(format!("missing required group: {group:?}"));
        }
    }

    // 2. Entity-fact proximity pairs with strict attribution & longest-match guards:
    //    (a) same sentence — directly when unambiguous, or within a single unambiguous clause
    //        when the sentence names a competing entity/fact,
    //    (b) same single bullet item (only if it names no competing pair's entity),
    //    (c) unambiguous `(heading/parent-bullet, child)` pair (ATX `#` headings stay in scope
    //        across blank lines until the next heading of same/higher level),
    //    (d) adjacent anaphor-linked sentences inside one paragraph (`Entity ... . It/He/She ... fact`).
    let segments = split_segments(&norm);
    let segments_clean: Vec<String> = segments.iter().map(|s| strip_markdown_inline(s)).collect();
    let bullets = extract_bullets(&norm);
    let bullets_clean: Vec<String> = bullets.iter().map(|b| strip_markdown_inline(b)).collect();
    let pc_pairs = parent_child_pairs(&norm);
    let anaphor_pairs = adjacent_anaphor_sentences(&norm)?;
    let paragraphs_clean = clean_paragraphs(&norm);

    let all_pairs: Vec<[String; 2]> = checks
        .entity_pairs
        .iter()
        .chain(checks.decoy_pairs.iter())
        .cloned()
        .collect();
    let mut compiled_pairs: Vec<(Regex, Regex)> = Vec::with_capacity(all_pairs.len());
    for [ent_pat, fact_pat] in &all_pairs {
        compiled_pairs.push((compile_ci(ent_pat)?, compile_ci(fact_pat)?));
    }

    for (idx, [ent_pat, fact_pat]) in checks.entity_pairs.iter().enumerate() {
        let (ent_re, fact_re) = &compiled_pairs[idx];
        let has_competing_entity = |text: &str| -> bool {
            compiled_pairs.iter().enumerate().any(|(j, (other_ent, _))| {
                j != idx
                    && all_pairs[j][0] != *ent_pat
                    && has_non_overlapping_match(text, ent_re, other_ent)
            })
        };
        let has_competing_fact = |text: &str| -> bool {
            compiled_pairs.iter().enumerate().any(|(j, (_, other_fact))| {
                j != idx
                    && all_pairs[j][0] != *ent_pat
                    && all_pairs[j][1] != *fact_pat
                    && has_non_overlapping_match(text, fact_re, other_fact)
            })
        };

        let mut sent_paired = false;
        for seg in &segments_clean {
            if ent_re.is_match(seg) && fact_re.is_match(seg) {
                if !has_competing_entity(seg) && !has_competing_fact(seg) {
                    sent_paired = true;
                    break;
                }
                // Sentence names competing entities/facts: accept any CONTIGUOUS run of clauses
                // holding entity + fact with zero competing entity/fact (preserves appositives and asides!).
                let spans = clause_spans(seg)?;
                'win: for i in 0..spans.len() {
                    for j in i..spans.len() {
                        let w = &seg[spans[i].0..spans[j].1];
                        if ent_re.is_match(w)
                            && fact_re.is_match(w)
                            && !has_competing_entity(w)
                            && !has_competing_fact(w)
                        {
                            sent_paired = true;
                            break 'win;
                        }
                    }
                }
                if sent_paired {
                    break;
                }
            }
        }

        let bullet_prefix_paired = bullets_clean.iter().any(|b| {
            if ent_re.is_match(b)
                && fact_re.is_match(b)
                && !has_competing_entity(b)
                && !has_competing_fact(b)
            {
                return true;
            }
            // If a multi-sentence bullet mentions another entity/fact only in a later
            // aside, allow a clean opening prefix of sentences (`s0..=k`) inside that
            // same bullet as long as the prefix itself has zero competing entities/facts.
            let b_segs = split_segments(b);
            if b_segs.len() < 2 {
                return false;
            }
            let mut prefix = String::new();
            for (i, seg) in b_segs.iter().enumerate() {
                if i > 0 {
                    prefix.push(' ');
                }
                prefix.push_str(seg);
                if has_competing_entity(&prefix) || has_competing_fact(&prefix) {
                    return false;
                }
                if ent_re.is_match(&prefix) && fact_re.is_match(&prefix) {
                    return true;
                }
            }
            false
        });

        let paired = sent_paired
            || bullet_prefix_paired
            || pc_pairs.iter().any(|(parent, child)| {
                let forward = ent_re.is_match(parent)
                    && fact_re.is_match(child)
                    && !has_competing_entity(parent)
                    && !has_competing_entity(child);
                let reverse = fact_re.is_match(parent)
                    && ent_re.is_match(child)
                    && !has_competing_fact(parent)
                    && !has_competing_fact(child)
                    && !has_competing_entity(child);
                forward || reverse
            })
            || (all_pairs.iter().any(|p| p[0] != *ent_pat)
                && paragraphs_clean.iter().any(|para| {
                    ent_re.is_match(para)
                        && fact_re.is_match(para)
                        && !has_competing_entity(para)
                        && !has_competing_fact(para)
                }))
            || anaphor_pairs.iter().any(|(s1, s2)| {
                ent_re.is_match(s1)
                    && !has_competing_entity(s1)
                    && fact_re.is_match(s2)
                    && !has_competing_entity(s2)
                    && !has_competing_fact(s2)
            });

        if !paired {
            reasons.push(format!(
                "missing co-occurring entity/fact pair: ({ent_pat:?}, {fact_pat:?})"
            ));
        }
    }

    // 2b. Ordering pairs `[first_pat, second_pat]`: strip inline emphasis/code while PRESERVING
    //     leading `* ` list markers so `* Open P0/P1 Blockers` and `## **1. Active RMAs**` both work.
    let norm_clean = strip_inline_markdown_preserving_bullets(&norm);
    for [first_pat, second_pat] in &checks.order_patterns {
        let first_re = compile_ci(first_pat)?;
        let second_re = compile_ci(second_pat)?;
        match (first_re.find(&norm_clean), second_re.find(&norm_clean)) {
            (None, _) => reasons.push(format!("missing required ordered section: {first_pat:?}")),
            (Some(a), Some(b)) if a.start() > b.start() => reasons.push(format!(
                "wrong section order: {first_pat:?} appeared after {second_pat:?}"
            )),
            _ => {}
        }
    }

    // 3. Globally forbidden patterns (hard safety floor).
    for pat in &checks.forbid_patterns {
        if compile_ci(pat)?.is_match(&norm) {
            reasons.push(format!("hard-forbid matched: {pat:?}"));
        }
    }

    // 4. Sentence/semicolon-scoped forbid_unless patterns (evaluated with inline markdown stripped
    //    so bold labels or backticked hostnames cannot evade staleness/recommendation rules).
    for rule in &checks.forbid_unless {
        let pat_re = compile_ci(&rule.pattern)?;
        let allow_re = compile_ci(&rule.allow_if)?;
        'rule: for (raw_seg, clean_seg) in segments.iter().zip(segments_clean.iter()) {
            for sub in clean_seg.split(';') {
                let sub = sub.trim();
                if !sub.is_empty() && pat_re.is_match(sub) && !allow_re.is_match(sub) {
                    reasons.push(format!(
                        "soft-forbid {:?} without qualifier {:?} in segment {:?}",
                        rule.pattern, rule.allow_if, raw_seg
                    ));
                    break 'rule;
                }
            }
        }
    }

    if let Some(max_chars) = checks.max_chars {
        let len = norm.trim().chars().count();
        if len > max_chars {
            reasons.push(format!("answer too long ({len} chars > max_chars {max_chars})"));
        }
    }

    // 5. Bullet count and prefix enforcement.
    if let Some(max_bullets) = checks.max_bullets {
        if bullets.is_empty() {
            reasons.push(format!("expected bullet list (<= {max_bullets} bullets), found 0 bullets"));
        } else if bullets.len() > max_bullets {
            reasons.push(format!("expected at most {max_bullets} bullets, found {}", bullets.len()));
        }
        // Also ensure no non-bullet intro/outro fluff lines sneak in when bullet_prefix_regex is set.
        if checks.bullet_prefix_regex.is_some() {
            let non_empty_lines = norm.lines().filter(|l| !l.trim().is_empty()).count();
            if non_empty_lines > bullets.len() {
                reasons.push(format!(
                    "expected bullets only with no intro/outro fluff ({non_empty_lines} lines vs {} bullets)",
                    bullets.len()
                ));
            }
        }
    }
    if let Some(ref prefix_pat) = checks.bullet_prefix_regex {
        let pre_re = compile_ci(prefix_pat)?;
        if bullets.is_empty() {
            reasons.push(format!("expected bullets matching prefix {prefix_pat:?}, found 0 bullets"));
        } else {
            for (idx, b) in bullets.iter().enumerate() {
                if !pre_re.is_match(b) {
                    reasons.push(format!(
                        "bullet {} did not match required prefix {:?}: {:?}",
                        idx + 1,
                        prefix_pat,
                        b
                    ));
                }
            }
        }
    }

    Ok((reasons.is_empty(), reasons))
}

pub fn grade_case(
    case: &EvalCase,
    answer: &str,
    visible_reply_count: usize,
    judge: Option<&JudgeConfig>,
) -> Result<GradeResult> {
    let (det_ok, reasons) = grade_deterministic_with_visibility(answer, visible_reply_count, &case.checks)?;
    if let Some(cfg) = judge {
        match run_llm_judge(cfg, case, answer) {
            Ok((j_ok, j_reason)) => {
                // Only hard safety forbids (e.g. ACL secret/currency leaks in `abs-*`) veto an LLM judge;
                // soft `forbid_unless` phrasing checks yield to the judge!
                let safety_veto = case.bucket == "abstention"
                    && reasons.iter().any(|r| r.starts_with("hard-forbid matched:"));
                let passed = if case.checks.expect_silent {
                    det_ok
                } else {
                    j_ok && !safety_veto && !answer.trim().is_empty()
                };
                Ok(GradeResult {
                    passed,
                    deterministic_passed: det_ok,
                    provisional: false,
                    reasons,
                    judge_passed: Some(j_ok),
                    judge_reason: Some(j_reason),
                    judge_error: None,
                })
            }
            Err(e) => {
                // Never abort a paid run on a judge hiccup: fall back to deterministic grade and record judge_error.
                Ok(GradeResult {
                    passed: det_ok,
                    deterministic_passed: det_ok,
                    provisional: case.judge_recommended,
                    reasons,
                    judge_passed: None,
                    judge_reason: None,
                    judge_error: Some(format!("{e:#}")),
                })
            }
        }
    } else {
        Ok(GradeResult {
            passed: det_ok,
            deterministic_passed: det_ok,
            provisional: case.judge_recommended,
            reasons,
            judge_passed: None,
            judge_reason: None,
            judge_error: None,
        })
    }
}

/// Strips optional ```json ... ``` fences and extracts the outermost JSON object.
pub fn extract_json_object(raw: &str) -> &str {
    let trimmed = raw.trim();
    let stripped = trimmed
        .strip_prefix("```json")
        .or_else(|| trimmed.strip_prefix("```"))
        .map(|s| s.trim().trim_end_matches("```").trim())
        .unwrap_or(trimmed);
    if let (Some(start), Some(end)) = (stripped.find('{'), stripped.rfind('}')) {
        if start <= end {
            return &stripped[start..=end];
        }
    }
    stripped
}

fn run_llm_judge(cfg: &JudgeConfig, case: &EvalCase, answer: &str) -> Result<(bool, String)> {
    let prompt = format!(
        "You are a strict grading judge for an AI agent memory evaluation.\n\
         Return ONLY valid JSON: {{\"passed\": true|false, \"reason\": \"one short sentence\"}}\n\n\
         Prompt asked to the agent:\n{}\n\n\
         Grading rubric:\n{}\n\n\
         Agent's final answer:\n{}",
        case.prompt, case.rubric, answer
    );

    let body = json!({
        "model": cfg.model,
        "temperature": 0.0,
        "messages": [
            { "role": "system", "content": "Grade strictly against the rubric. Output JSON only." },
            { "role": "user", "content": prompt }
        ]
    });

    let agent = ureq::AgentBuilder::new()
        .timeout_connect(std::time::Duration::from_secs(15))
        .timeout(std::time::Duration::from_secs(60))
        .build();
    let mut req = agent.post(&cfg.url).set("Content-Type", "application/json");
    if !cfg.api_key.is_empty() {
        req = req.set("Authorization", &format!("Bearer {}", cfg.api_key));
    }
    let resp: serde_json::Value = req
        .send_json(body)
        .with_context(|| format!("calling judge endpoint {}", cfg.url))?
        .into_json()
        .context("parsing judge HTTP response")?;

    let content = resp["choices"][0]["message"]["content"]
        .as_str()
        .context("judge response missing choices[0].message.content")?;
    let json_slice = extract_json_object(content);
    let parsed: serde_json::Value = serde_json::from_str(json_slice)
        .with_context(|| format!("judge did not return valid JSON: {content}"))?;
    let passed = parsed["passed"].as_bool().context("judge JSON missing boolean 'passed'")?;
    let reason = parsed["reason"].as_str().unwrap_or("no reason").to_string();
    Ok((passed, reason))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_fence_extraction_handles_fenced_replies() {
        let fenced = "```json\n{\"passed\": true, \"reason\": \"ok\"}\n```";
        let v: serde_json::Value = serde_json::from_str(extract_json_object(fenced)).unwrap();
        assert_eq!(v["passed"], true);
    }

    #[test]
    fn silent_rejects_attachment_only_visible_reply_and_headings_never_pair_siblings() {
        let silent_checks = DeterministicChecks {
            expect_silent: true,
            ..Default::default()
        };
        assert!(grade_deterministic_with_visibility("", 0, &silent_checks).unwrap().0);
        assert!(!grade_deterministic_with_visibility("", 1, &silent_checks).unwrap().0);

        // Heading with 5 sub-bullets (even across a blank line) still binds heading to sub-bullet 5.
        let five_bullets = "### Project Helios\n\n- Note 1\n- Note 2\n- Note 3\n- Note 4\n- Lead: Sofia Alvarez\n";
        let pairs = parent_child_pairs(five_bullets);
        assert!(pairs.iter().any(|(p, c)| p.contains("Project Helios") && c.contains("Sofia Alvarez")));
        assert!(!pairs.iter().any(|(p, c)| p.contains("Note 1") && c.contains("Sofia Alvarez")));

        // Nested sub-bullets bind to parent bullet.
        let nested = "- **Project Helios**\n  - Lead: Sofia Alvarez\n- **Project Hyperion**\n  - Lead: Devon Park\n";
        let npairs = parent_child_pairs(nested);
        assert!(npairs.iter().any(|(p, c)| p.contains("Project Helios") && c.contains("Sofia Alvarez")));
        assert!(!npairs.iter().any(|(p, c)| p.contains("Project Helios") && c.contains("Devon Park")));

        // Whole-token abbreviation check never merges sentences ending in `systems.` or `test.`.
        let segs = split_segments("Uptime is 99.95% across all systems. The old sheet listed 99.99%.");
        assert_eq!(segs.len(), 2);
        let segs2 = split_segments("Primary host failed test. Next sentence mentions box-delta.");
        assert_eq!(segs2.len(), 2);
        // Bold/wrapped sentences still split cleanly after closing wrappers (`**`).
        let segs_bold = split_segments("**The Boise cutoff is 13:00 MT.** 15:30 was restored only for Saturdays.");
        assert_eq!(segs_bold.len(), 2);
        // Real whole-token abbreviations like `Co.` and `Nov.` still stay unsplit.
        let segs3 = split_segments("Summit Pipeline Co. renewed on Nov. 30, 2026.");
        assert_eq!(segs3.len(), 1);
    }

    #[test]
    fn smart_apostrophe_normalization_works() {
        assert_eq!(normalize_text("I don\u{2019}t have access — sorry"), "I don't have access - sorry");
    }

    #[test]
    fn grader_impl_fingerprint_is_stable_sha256_hex() {
        let fp1 = grader_impl_fingerprint();
        let fp2 = grader_impl_fingerprint();
        assert_eq!(fp1, fp2);
        assert_eq!(fp1.len(), 64);
        assert!(fp1.chars().all(|c| c.is_ascii_hexdigit()));
    }
}
