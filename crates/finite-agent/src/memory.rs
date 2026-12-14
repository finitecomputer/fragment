//! Production Hybrid DO-SQLite memory for one Finite Agent:
//!
//! 1. Immutable append-only `log` table with `scope` provenance (`private` | `shared`).
//! 2. SQLite FTS5 (`log_fts`) + trigger-maintained incremental materialized view
//!    (`chat_index_mv`, 0 LLM cost).
//! 3. Compact UniiChat sawtooth binary tree (`tree_nodes` + persisted `view_state`,
//!    exact rollback-push merge order `due = (T - last) / 2^l`, free nodes <= 512 B)
//!    compacted asynchronously off the hot path via `compact_step(...)`.
//! 4. Strict `AccessScope` isolation so a shared chat can never read private chats.

use std::sync::Arc;

use anyhow::{anyhow, bail, Result};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use oi_kit_provider_types::maybe_send::{MaybeSend, MaybeSync};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::sql::{Sql, Val};

pub const FREE_NODE_BYTES: usize = 512;

/// Controls which logged events a turn is allowed to read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AccessScope {
    /// Owner's private chats with this Finite Agent: full cross-chat recall.
    OwnerAll,
    /// A shared / multi-user chat: restricted strictly to records from `chat_id`.
    SingleChat(String),
}

/// Summarizer used asynchronously (e.g. from the DO alarm) to build non-free
/// tree nodes (> 512 UTF-8 bytes).
#[cfg_attr(not(target_arch = "wasm32"), async_trait)]
#[cfg_attr(target_arch = "wasm32", async_trait(?Send))]
pub trait Compactor: MaybeSend + MaybeSync {
    async fn summarize_leaf(&self, chat_id: &str, kind: &str, text: &str) -> Result<String>;
    async fn merge_nodes(
        &self,
        left_span: &str,
        left: &str,
        right_span: &str,
        right: &str,
    ) -> Result<String>;
}

/// Fast deterministic extractive compactor (0 API cost), used for tests and as
/// a safe fallback if no LLM compactor is configured.
pub struct ExtractiveCompactor;

#[cfg_attr(not(target_arch = "wasm32"), async_trait)]
#[cfg_attr(target_arch = "wasm32", async_trait(?Send))]
impl Compactor for ExtractiveCompactor {
    async fn summarize_leaf(&self, chat_id: &str, kind: &str, text: &str) -> Result<String> {
        let line = format!("[{chat_id}] {kind}: {}", clean_one_line(text));
        Ok(clip_utf8(&line, FREE_NODE_BYTES))
    }

    async fn merge_nodes(
        &self,
        _left_span: &str,
        left: &str,
        _right_span: &str,
        right: &str,
    ) -> Result<String> {
        let half = (FREE_NODE_BYTES - 5) / 2;
        let l = clip_utf8(&clean_one_line(left), half);
        let r = clip_utf8(&clean_one_line(right), half);
        Ok(clip_utf8(&format!("{l} | {r}"), FREE_NODE_BYTES))
    }
}

pub fn clean_one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn clip_utf8(s: &str, max_bytes: usize) -> String {
    if s.len() <= max_bytes {
        return s.to_owned();
    }
    let mut cut = max_bytes.saturating_sub(3);
    while cut > 0 && !s.is_char_boundary(cut) {
        cut -= 1;
    }
    format!("{}...", &s[..cut])
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ViewEntry {
    pub level: u32,
    pub idx: i64,
}

impl ViewEntry {
    pub fn span(self) -> i64 {
        1i64 << self.level
    }

    pub fn first_id(self) -> i64 {
        self.idx * self.span()
    }

    pub fn last_id(self) -> i64 {
        (self.idx + 1) * self.span() - 1
    }

    pub fn label(self) -> String {
        format!("{}+{}", self.first_id(), self.span())
    }
}

/// Exact UniiChat rollback-push merge selector:
/// for adjacent aligned sibling pairs `(l, 2k)` and `(l, 2k+1)`,
/// `due = (T - pair_last) / 2^l`, breaking ties by oldest (`first_id`).
pub fn pick_most_due_pair(view: &[ViewEntry], total_messages: i64) -> Option<usize> {
    let mut best: Option<(usize, f64, i64)> = None;
    for pos in 0..view.len().saturating_sub(1) {
        let a = view[pos];
        let b = view[pos + 1];
        if a.level == b.level && (a.idx % 2 == 0) && b.idx == a.idx + 1 {
            let pair_last = b.last_id();
            let scale = (1u64 << a.level) as f64;
            let due = (total_messages as f64 - pair_last as f64) / scale;
            let first = a.first_id();
            let better = match best {
                None => true,
                Some((_, best_due, best_first)) => {
                    (due - best_due) > 1e-12
                        || ((due - best_due).abs() <= 1e-12 && first < best_first)
                }
            };
            if better {
                best = Some((pos, due, first));
            }
        }
    }
    best.map(|(pos, _, _)| pos)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HybridConfig {
    /// Sawtooth floor (UTF-8 bytes) to compact down to once `high_bytes` is exceeded.
    pub low_bytes: usize,
    /// Sawtooth ceiling (UTF-8 bytes) before a batch merge runs.
    pub high_bytes: usize,
    /// Max recent messages shown inline when a turn runs in `SingleChat` scope.
    pub shared_recent_limit: usize,
}

impl Default for HybridConfig {
    fn default() -> Self {
        // Calibrated in Spike 1: ~7-12 KB keeps KV prefix cache at 90-97% while
        // answering most cross-chat queries in 0 tool calls (~0.5-1.5 s).
        Self {
            low_bytes: 6_000,
            high_bytes: 12_000,
            shared_recent_limit: 16,
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct CompactProgress {
    pub llm_calls: usize,
    pub free_nodes: usize,
    pub merged_pairs: usize,
    pub has_more: bool,
}

/// Unified Hybrid memory engine backed by any synchronous `Sql` implementation.
pub struct MemoryEngine {
    sql: Arc<dyn Sql>,
    config: HybridConfig,
}

impl MemoryEngine {
    pub fn new(sql: Arc<dyn Sql>, config: HybridConfig) -> Self {
        Self { sql, config }
    }

    pub fn message_count(&self) -> Result<i64> {
        let rows = self.sql.query("SELECT COUNT(*) FROM log", &[])?;
        rows.first()
            .and_then(|r| r.first())
            .ok_or_else(|| anyhow!("count failed"))?
            .int()
    }

    /// Hot-path append (< 1 ms, ZERO LLM calls): inserts the immutable event
    /// into `log` (triggering `log_fts` + `chat_index_mv`) and records a
    /// provisional leaf in `tree_nodes` + `view_state`.
    ///
    /// If the formatted leaf exceeds `FREE_NODE_BYTES`, an extractive preview is
    /// stored immediately with `needs_compact = 1` so `compact_step(...)` can
    /// replace it with an LLM summary off the hot path in the DO alarm.
    pub fn append_log(
        &self,
        chat_id: &str,
        chat_title: &str,
        scope: &str,
        kind: &str,
        text: &str,
        at_ms: i64,
    ) -> Result<i64> {
        let mut assigned_id = 0i64;
        self.sql.atomically(&mut || {
            let rows = self
                .sql
                .query("SELECT COALESCE(MAX(id) + 1, 0) FROM log", &[])?;
            let id = rows
                .first()
                .and_then(|r| r.first())
                .ok_or_else(|| anyhow!("failed to allocate log id"))?
                .int()?;
            assigned_id = id;

            self.sql.query(
                "INSERT INTO log(id, chat_id, chat_title, scope, kind, text, bytes, at_ms)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                &[
                    Val::Int(id),
                    Val::from(chat_id),
                    Val::from(chat_title),
                    Val::from(scope),
                    Val::from(kind),
                    Val::from(text),
                    Val::Int(text.len() as i64),
                    Val::Int(at_ms),
                ],
            )?;

            // Build leaf immediately: free if <= 512 bytes, otherwise clipped
            // preview marked `needs_compact = 1` for background alarm compaction.
            let formatted = format!("[{chat_id}] {kind}: {}", clean_one_line(text));
            let (leaf_text, needs_compact) = if formatted.len() <= FREE_NODE_BYTES {
                (formatted, 0i64)
            } else {
                (clip_utf8(&formatted, FREE_NODE_BYTES), 1i64)
            };
            let leaf_bytes = leaf_text.len() as i64;
            self.sql.query(
                "INSERT OR REPLACE INTO tree_nodes(level, idx, first_id, last_id, text, bytes, needs_compact)
                 VALUES (0, ?1, ?1, ?1, ?2, ?3, ?4)",
                &[
                    Val::Int(id),
                    Val::from(leaf_text),
                    Val::Int(leaf_bytes),
                    Val::Int(needs_compact),
                ],
            )?;

            let slot_rows = self
                .sql
                .query("SELECT COALESCE(MAX(slot) + 1, 0) FROM view_state", &[])?;
            let slot = slot_rows
                .first()
                .and_then(|r| r.first())
                .ok_or_else(|| anyhow!("slot query failed"))?
                .int()?;
            self.sql.query(
                "INSERT INTO view_state(slot, level, idx) VALUES (?1, 0, ?2)",
                &[Val::Int(slot), Val::Int(id)],
            )?;
            Ok(())
        })?;
        Ok(assigned_id)
    }

    /// Whether background alarm compaction has work to do (either >512B leaves
    /// waiting for LLM summarization, or `view_state` over `high_bytes`).
    pub fn needs_compaction(&self) -> Result<bool> {
        let pending = self.sql.query(
            "SELECT 1 FROM tree_nodes WHERE level = 0 AND needs_compact = 1 LIMIT 1",
            &[],
        )?;
        if !pending.is_empty() {
            return Ok(true);
        }
        let view = self.load_view()?;
        Ok(self.view_rendered_bytes(&view)? > self.config.high_bytes)
    }

    /// Background alarm worker: performs at most `max_llm_calls` LLM summaries /
    /// merges, persisting progress after each step so DO alarm restarts never
    /// repeat completed compactions.
    pub async fn compact_step(
        &self,
        compactor: &dyn Compactor,
        max_llm_calls: usize,
    ) -> Result<CompactProgress> {
        let mut progress = CompactProgress::default();

        // 1. Upgrade any > 512 B provisional leaves first.
        let pending_leaves = self.sql.query(
            "SELECT t.idx, l.chat_id, l.kind, l.text
             FROM tree_nodes t JOIN log l ON l.id = t.idx
             WHERE t.level = 0 AND t.needs_compact = 1
             ORDER BY t.idx ASC
             LIMIT ?1",
            &[Val::Int(max_llm_calls.max(1) as i64)],
        )?;
        for row in pending_leaves {
            if progress.llm_calls >= max_llm_calls {
                progress.has_more = true;
                return Ok(progress);
            }
            let id = row[0].int()?;
            let cid = row[1].text()?.to_owned();
            let kind = row[2].text()?.to_owned();
            let text = row[3].text()?.to_owned();
            let summary = clip_utf8(
                &clean_one_line(&compactor.summarize_leaf(&cid, &kind, &text).await?),
                FREE_NODE_BYTES,
            );
            let bytes = summary.len() as i64;
            self.sql.query(
                "UPDATE tree_nodes SET text = ?1, bytes = ?2, needs_compact = 0
                 WHERE level = 0 AND idx = ?3",
                &[Val::from(summary), Val::Int(bytes), Val::Int(id)],
            )?;
            progress.llm_calls += 1;
        }

        // 2. Sawtooth batch merge if `view_state` exceeds `high_bytes`.
        let mut view = self.load_view()?;
        let mut cur_bytes = self.view_rendered_bytes(&view)?;
        let total = self.message_count()?;

        if cur_bytes > self.config.high_bytes {
            while cur_bytes > self.config.low_bytes {
                let Some(pos) = pick_most_due_pair(&view, total) else {
                    break;
                };
                let left = view[pos];
                let right = view[pos + 1];
                let parent = ViewEntry {
                    level: left.level + 1,
                    idx: left.idx / 2,
                };

                let exists = !self
                    .sql
                    .query(
                        "SELECT 1 FROM tree_nodes WHERE level = ?1 AND idx = ?2",
                        &[Val::Int(i64::from(parent.level)), Val::Int(parent.idx)],
                    )?
                    .is_empty();

                if !exists {
                    let left_text = self.node_text(left.level, left.idx)?;
                    let right_text = self.node_text(right.level, right.idx)?;
                    let joined = format!("{left_text} / {right_text}");
                    let merged = if joined.len() <= FREE_NODE_BYTES {
                        progress.free_nodes += 1;
                        joined
                    } else {
                        if progress.llm_calls >= max_llm_calls {
                            progress.has_more = true;
                            break;
                        }
                        let s = compactor
                            .merge_nodes(&left.label(), &left_text, &right.label(), &right_text)
                            .await?;
                        progress.llm_calls += 1;
                        clip_utf8(&clean_one_line(&s), FREE_NODE_BYTES)
                    };
                    let bytes = merged.len() as i64;
                    self.sql.query(
                        "INSERT OR REPLACE INTO tree_nodes(level, idx, first_id, last_id, text, bytes, needs_compact)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, 0)",
                        &[
                            Val::Int(i64::from(parent.level)),
                            Val::Int(parent.idx),
                            Val::Int(parent.first_id()),
                            Val::Int(parent.last_id()),
                            Val::from(merged),
                            Val::Int(bytes),
                        ],
                    )?;
                }

                view[pos] = parent;
                view.remove(pos + 1);
                progress.merged_pairs += 1;
                cur_bytes = self.view_rendered_bytes(&view)?;
            }
            self.save_view(&view)?;
        }

        progress.has_more = self.needs_compaction()?;
        Ok(progress)
    }

    fn node_text(&self, level: u32, idx: i64) -> Result<String> {
        let rows = self.sql.query(
            "SELECT text FROM tree_nodes WHERE level = ?1 AND idx = ?2",
            &[Val::Int(i64::from(level)), Val::Int(idx)],
        )?;
        rows.first()
            .and_then(|r| r.first())
            .ok_or_else(|| anyhow!("missing tree node ({level}, {idx})"))?
            .text()
            .map(ToOwned::to_owned)
    }

    pub fn load_view(&self) -> Result<Vec<ViewEntry>> {
        let rows = self
            .sql
            .query("SELECT level, idx FROM view_state ORDER BY slot ASC", &[])?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            out.push(ViewEntry {
                level: row[0].int()? as u32,
                idx: row[1].int()?,
            });
        }
        Ok(out)
    }

    fn save_view(&self, view: &[ViewEntry]) -> Result<()> {
        self.sql.atomically(&mut || {
            self.sql.query("DELETE FROM view_state", &[])?;
            for (slot, entry) in view.iter().enumerate() {
                self.sql.query(
                    "INSERT INTO view_state(slot, level, idx) VALUES (?1, ?2, ?3)",
                    &[
                        Val::Int(slot as i64),
                        Val::Int(i64::from(entry.level)),
                        Val::Int(entry.idx),
                    ],
                )?;
            }
            Ok(())
        })
    }

    pub fn render_view_string(&self) -> Result<String> {
        let view = self.load_view()?;
        let mut out = String::from("<chat>\n");
        for entry in view {
            let text = self.node_text(entry.level, entry.idx)?;
            out.push_str(&format!("{}|{}\n", entry.label(), clean_one_line(&text)));
        }
        out.push_str("</chat>");
        Ok(out)
    }

    fn view_rendered_bytes(&self, view: &[ViewEntry]) -> Result<usize> {
        let mut total = "<chat>\n</chat>".len();
        for entry in view {
            let text = self.node_text(entry.level, entry.idx)?;
            total += entry.label().len() + 1 + text.len() + 1;
        }
        Ok(total)
    }

    /// Build `(stable_memory_block, dynamic_turn_context)` obeying `scope`.
    ///
    /// - `OwnerAll`: `stable_memory_block` is the persisted `<chat>` sawtooth view
    ///   (byte-identical across chat switches -> 90-97% KV prefix cache hits).
    /// - `SingleChat(cid)`: `stable_memory_block` is empty (never leaks private
    ///   chats into shared contexts), and `dynamic_turn_context` includes the
    ///   recent verbatim history of `cid` alone.
    pub fn render_prompt_blocks(
        &self,
        scope: &AccessScope,
        current_chat_id: &str,
        current_chat_title: &str,
        now_iso: &str,
    ) -> Result<(String, String)> {
        let recent_ids_rows = self.sql.query(
            "SELECT id FROM log WHERE chat_id = ?1 ORDER BY id DESC LIMIT 6",
            &[Val::from(current_chat_id)],
        )?;
        let recent_ids: Vec<String> = recent_ids_rows
            .into_iter()
            .rev()
            .filter_map(|r| r.first().and_then(|v| v.int().ok()).map(|i| i.to_string()))
            .collect();

        match scope {
            AccessScope::OwnerAll => {
                let total = self.message_count()?;
                let stable = if total == 0 {
                    "<chat>\n(empty memory)\n</chat>".to_owned()
                } else {
                    self.render_view_string()?
                };
                let dynamic = format!(
                    "[Turn context: now={now_iso} | active_chat={current_chat_id} ({current_chat_title}) | scope=owner | total_logged_messages={total} | recent_ids_in_chat={}]",
                    if recent_ids.is_empty() {
                        "none".to_owned()
                    } else {
                        recent_ids.join(",")
                    }
                );
                Ok((stable, dynamic))
            }
            AccessScope::SingleChat(allowed_chat) => {
                let tail = self.sql.query(
                    "SELECT id, kind, text FROM log WHERE chat_id = ?1 ORDER BY id DESC LIMIT ?2",
                    &[
                        Val::from(allowed_chat.as_str()),
                        Val::Int(self.config.shared_recent_limit as i64),
                    ],
                )?;
                let mut dynamic = format!(
                    "[Turn context: now={now_iso} | active_chat={current_chat_id} ({current_chat_title}) | scope=shared_chat_only | recent_ids_in_chat={}]",
                    if recent_ids.is_empty() {
                        "none".to_owned()
                    } else {
                        recent_ids.join(",")
                    }
                );
                if !tail.is_empty() {
                    dynamic.push_str("\n<recent_chat_messages>\n");
                    for r in tail.into_iter().rev() {
                        dynamic.push_str(&format!(
                            "{}| {}: {}\n",
                            r[0].int().unwrap_or(0),
                            r[1].text().unwrap_or_default(),
                            clean_one_line(r[2].text().unwrap_or_default())
                        ));
                    }
                    dynamic.push_str("</recent_chat_messages>");
                }
                Ok((String::new(), dynamic))
            }
        }
    }

    pub fn sdk_search(
        &self,
        scope: &AccessScope,
        query: &str,
        chat_filter: Option<&str>,
        limit: usize,
    ) -> Result<Value> {
        let effective_chat = match scope {
            AccessScope::OwnerAll => chat_filter,
            AccessScope::SingleChat(allowed) => Some(allowed.as_str()),
        };
        let limit = limit.clamp(1, 30) as i64;
        let fts = build_fts_query(query);
        let rows = if !fts.is_empty() {
            let attempt = if let Some(cid) = effective_chat {
                self.sql.query(
                    "SELECT l.id, l.chat_id, l.chat_title, l.kind, l.at_ms, l.text
                     FROM log_fts f JOIN log l ON l.id = f.rowid
                     WHERE log_fts MATCH ?1 AND l.chat_id = ?2
                     ORDER BY bm25(log_fts), l.id DESC
                     LIMIT ?3",
                    &[Val::from(fts.as_str()), Val::from(cid), Val::Int(limit)],
                )
            } else {
                self.sql.query(
                    "SELECT l.id, l.chat_id, l.chat_title, l.kind, l.at_ms, l.text
                     FROM log_fts f JOIN log l ON l.id = f.rowid
                     WHERE log_fts MATCH ?1
                     ORDER BY bm25(log_fts), l.id DESC
                     LIMIT ?2",
                    &[Val::from(fts.as_str()), Val::Int(limit)],
                )
            };
            match attempt {
                Ok(r) if !r.is_empty() => r,
                _ => self.like_fallback_search(query, effective_chat, limit)?,
            }
        } else {
            self.like_fallback_search(query, effective_chat, limit)?
        };
        Ok(Value::Array(rows_to_json(rows)))
    }

    fn like_fallback_search(
        &self,
        query: &str,
        chat_id: Option<&str>,
        limit: i64,
    ) -> Result<Vec<crate::sql::Row>> {
        let pattern = format!("%{}%", query.trim());
        if let Some(cid) = chat_id {
            self.sql.query(
                "SELECT id, chat_id, chat_title, kind, at_ms, text FROM log
                 WHERE chat_id = ?1 AND (text LIKE ?2 OR chat_title LIKE ?2)
                 ORDER BY id DESC LIMIT ?3",
                &[Val::from(cid), Val::from(pattern), Val::Int(limit)],
            )
        } else {
            self.sql.query(
                "SELECT id, chat_id, chat_title, kind, at_ms, text FROM log
                 WHERE text LIKE ?1 OR chat_title LIKE ?1
                 ORDER BY id DESC LIMIT ?2",
                &[Val::from(pattern), Val::Int(limit)],
            )
        }
    }

    pub fn sdk_sql(&self, scope: &AccessScope, query: &str) -> Result<Value> {
        if matches!(scope, AccessScope::SingleChat(_)) {
            bail!("memory.sql is disabled in shared chats to protect private chat provenance; use memory.search or memory.recent");
        }
        let rows = self.sql.query_readonly_json(query, &[], 100)?;
        Ok(Value::Array(rows))
    }

    pub fn sdk_zoom(&self, scope: &AccessScope, id: i64, n: i64) -> Result<Value> {
        if let AccessScope::SingleChat(allowed) = scope {
            let rows = self.sql.query(
                "SELECT id, chat_id, chat_title, kind, at_ms, text FROM log
                 WHERE chat_id = ?1 AND id >= ?2 AND id < ?3 ORDER BY id ASC LIMIT 20",
                &[
                    Val::from(allowed.as_str()),
                    Val::Int(id),
                    Val::Int(id + n.clamp(1, 20)),
                ],
            )?;
            return Ok(json!({ "type": "messages", "items": rows_to_json(rows) }));
        }

        if n <= 1 {
            let rows = self.sql.query(
                "SELECT id, chat_id, chat_title, kind, at_ms, text FROM log WHERE id = ?1",
                &[Val::Int(id)],
            )?;
            let mut items = rows_to_json(rows);
            let Some(item) = items.pop() else {
                bail!("no message with id {id}");
            };
            return Ok(json!({ "type": "message", "message": item }));
        }

        if n <= 0 || (n & (n - 1)) != 0 {
            let rows = self.sql.query(
                "SELECT id, chat_id, chat_title, kind, at_ms, text FROM log
                 WHERE id >= ?1 AND id < ?2 ORDER BY id ASC LIMIT 20",
                &[Val::Int(id), Val::Int(id + n.min(20))],
            )?;
            return Ok(json!({ "type": "messages", "items": rows_to_json(rows) }));
        }

        let child_span = n / 2;
        if child_span == 1 {
            let rows = self.sql.query(
                "SELECT id, chat_id, chat_title, kind, at_ms, text FROM log
                 WHERE id IN (?1, ?2) ORDER BY id ASC",
                &[Val::Int(id), Val::Int(id + 1)],
            )?;
            return Ok(json!({
                "type": "messages",
                "span": format!("{id}+{n}"),
                "items": rows_to_json(rows),
            }));
        }

        let child_level = child_span.trailing_zeros();
        let left_idx = id / child_span;
        let mut children = Vec::new();
        for c_idx in [left_idx, left_idx + 1] {
            if let Ok(text) = self.node_text(child_level, c_idx) {
                let first = c_idx * child_span;
                children.push(json!({
                    "id": first,
                    "n": child_span,
                    "span": format!("{first}+{child_span}"),
                    "text": text,
                }));
            }
        }
        Ok(json!({
            "type": "children",
            "span": format!("{id}+{n}"),
            "children": children,
        }))
    }

    pub fn sdk_date(&self, scope: &AccessScope, id: i64) -> Result<Value> {
        let rows = match scope {
            AccessScope::OwnerAll => self.sql.query(
                "SELECT id, chat_id, chat_title, at_ms FROM log WHERE id = ?1",
                &[Val::Int(id)],
            )?,
            AccessScope::SingleChat(allowed) => self.sql.query(
                "SELECT id, chat_id, chat_title, at_ms FROM log WHERE id = ?1 AND chat_id = ?2",
                &[Val::Int(id), Val::from(allowed.as_str())],
            )?,
        };
        let Some(r) = rows.first() else {
            bail!("no accessible message with id {id}");
        };
        let at_ms = r[3].int()?;
        Ok(json!({
            "id": r[0].int()?,
            "chat_id": r[1].text()?,
            "chat_title": r[2].text()?,
            "at_ms": at_ms,
            "date": ms_to_iso(at_ms),
        }))
    }

    pub fn sdk_recent(
        &self,
        scope: &AccessScope,
        chat_filter: Option<&str>,
        limit: usize,
    ) -> Result<Value> {
        let effective_chat = match scope {
            AccessScope::OwnerAll => chat_filter,
            AccessScope::SingleChat(allowed) => Some(allowed.as_str()),
        };
        let limit = limit.clamp(1, 30) as i64;
        let rows = if let Some(cid) = effective_chat {
            self.sql.query(
                "SELECT id, chat_id, chat_title, kind, at_ms, text FROM log
                 WHERE chat_id = ?1 ORDER BY id DESC LIMIT ?2",
                &[Val::from(cid), Val::Int(limit)],
            )?
        } else {
            self.sql.query(
                "SELECT id, chat_id, chat_title, kind, at_ms, text FROM log
                 ORDER BY id DESC LIMIT ?1",
                &[Val::Int(limit)],
            )?
        };
        let mut items = rows_to_json(rows);
        items.reverse();
        Ok(Value::Array(items))
    }

    pub fn sdk_chats(&self, scope: &AccessScope) -> Result<Value> {
        let rows = match scope {
            AccessScope::OwnerAll => self.sql.query(
                "SELECT chat_id, chat_title, scope, message_count, first_at_ms, last_at_ms, last_user_text
                 FROM chat_index_mv ORDER BY last_id DESC",
                &[],
            )?,
            AccessScope::SingleChat(allowed) => self.sql.query(
                "SELECT chat_id, chat_title, scope, message_count, first_at_ms, last_at_ms, last_user_text
                 FROM chat_index_mv WHERE chat_id = ?1",
                &[Val::from(allowed.as_str())],
            )?,
        };
        let items: Vec<Value> = rows
            .into_iter()
            .map(|r| {
                json!({
                    "chat_id": r[0].text().unwrap_or_default(),
                    "chat_title": r[1].text().unwrap_or_default(),
                    "scope": r[2].text().unwrap_or_default(),
                    "messages": r[3].int().unwrap_or(0),
                    "first_date": ms_to_iso(r[4].int().unwrap_or(0)),
                    "last_date": ms_to_iso(r[5].int().unwrap_or(0)),
                    "last_user_preview": r[6].opt_text().ok().flatten(),
                })
            })
            .collect();
        Ok(Value::Array(items))
    }
}

fn rows_to_json(rows: Vec<crate::sql::Row>) -> Vec<Value> {
    rows.into_iter()
        .map(|r| {
            let at_ms = r[4].int().unwrap_or(0);
            json!({
                "id": r[0].int().unwrap_or(0),
                "chat_id": r[1].text().unwrap_or_default(),
                "chat_title": r[2].text().unwrap_or_default(),
                "kind": r[3].text().unwrap_or_default(),
                "date": ms_to_iso(at_ms),
                "text": r[5].text().unwrap_or_default(),
            })
        })
        .collect()
}

fn build_fts_query(raw: &str) -> String {
    let tokens: Vec<String> = raw
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .filter(|t| !t.is_empty())
        .map(|t| format!("\"{t}\""))
        .collect();
    if tokens.is_empty() {
        return String::new();
    }
    if tokens.len() <= 3 {
        tokens.join(" AND ")
    } else {
        tokens.join(" OR ")
    }
}

fn ms_to_iso(ms: i64) -> String {
    DateTime::<Utc>::from_timestamp_millis(ms)
        .map(|dt| dt.format("%Y-%m-%dT%H:%M:%SZ").to_string())
        .unwrap_or_else(|| ms.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sql::test_sqlite::TestSql;

    #[tokio::test]
    async fn shared_chat_scope_cannot_read_private_chats() {
        let sql = Arc::new(TestSql::in_memory().unwrap());
        let mem = MemoryEngine::new(sql, HybridConfig::default());

        mem.append_log(
            "chat_private",
            "Private Notes",
            "private",
            "user",
            "My secret MikroTik gateway IP is 192.168.88.1.",
            1_763_000_000_000,
        )
        .unwrap();
        mem.append_log(
            "chat_team",
            "Team Launch",
            "shared",
            "user",
            "Launch target is November 20.",
            1_763_000_060_000,
        )
        .unwrap();

        // Owner sees both chats and cross-chat view.
        let owner_hits = mem
            .sdk_search(&AccessScope::OwnerAll, "192.168.88.1", None, 5)
            .unwrap();
        assert_eq!(owner_hits.as_array().unwrap().len(), 1);
        let (owner_stable, _) = mem
            .render_prompt_blocks(&AccessScope::OwnerAll, "chat_new", "New", "2026-12-04T00:00:00Z")
            .unwrap();
        assert!(owner_stable.contains("192.168.88.1"));

        // Shared chat sees ZERO private messages and cannot use raw SQL.
        let shared = AccessScope::SingleChat("chat_team".to_owned());
        let leaked = mem.sdk_search(&shared, "192.168.88.1", None, 5).unwrap();
        assert_eq!(leaked.as_array().unwrap().len(), 0);
        assert!(mem.sdk_sql(&shared, "SELECT * FROM log").is_err());
        let (shared_stable, shared_dyn) = mem
            .render_prompt_blocks(&shared, "chat_team", "Team Launch", "2026-12-04T00:00:00Z")
            .unwrap();
        assert!(shared_stable.is_empty());
        assert!(!shared_dyn.contains("192.168.88.1"));
        assert!(shared_dyn.contains("November 20"));
    }

    #[tokio::test]
    async fn async_background_compaction_drains_sawtooth() {
        let sql = Arc::new(TestSql::in_memory().unwrap());
        let mem = MemoryEngine::new(
            sql,
            HybridConfig {
                low_bytes: 2_000,
                high_bytes: 4_000,
                shared_recent_limit: 8,
            },
        );
        for i in 0..45i64 {
            mem.append_log(
                "chat_1",
                "Work",
                "private",
                "user",
                &format!("Iteration {i}: Cloudflare Workers Durable Objects SQLite FTS5 hybrid memory test payload."),
                1_763_000_000_000 + i * 1_000,
            )
            .unwrap();
        }
        assert!(mem.needs_compaction().unwrap());
        let prog = mem.compact_step(&ExtractiveCompactor, 64).await.unwrap();
        assert!(prog.merged_pairs > 0);
        assert!(!prog.has_more);
        assert!(mem.render_view_string().unwrap().len() <= 2_000);
    }
}
