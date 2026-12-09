//! The platform's own agent runtime (docs/cloudflare-v1.md, decision 15:
//! "The platform has one runtime of its own, as it has one model route"):
//! a turn on `oi-kit`'s state machine, a memory index over what the agent
//! has read, and a streaming model client. It has no Fragment or Workers
//! dependency, so it runs in host tests, and the cell's `FiniteAgent`
//! object (cell/src/finite_agent/object.rs) wires it to the platform.

#![cfg_attr(target_arch = "wasm32", allow(clippy::arc_with_non_send_sync))]

pub mod memory;
pub mod prompt;
pub mod provider;
pub mod sql;
pub mod turn;

pub use anyhow;
pub use async_trait::async_trait;
pub use tokio_util::sync::CancellationToken;

/// Baseline SQLite schema for a `FiniteAgent` Durable Object (mirrors
/// `crates/core/migrations/finiteagent/0001_baseline.sql` byte for byte).
pub const SCHEMA_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS log (
    id INTEGER PRIMARY KEY,
    chat_id TEXT NOT NULL,
    chat_title TEXT NOT NULL,
    scope TEXT NOT NULL DEFAULT 'private',
    kind TEXT NOT NULL,
    text TEXT NOT NULL,
    bytes INTEGER NOT NULL,
    at_ms INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_log_chat_id ON log(chat_id, id);
CREATE INDEX IF NOT EXISTS idx_log_scope ON log(scope, id);

CREATE VIRTUAL TABLE IF NOT EXISTS log_fts USING fts5(
    text,
    chat_title,
    chat_id,
    content='log',
    content_rowid='id',
    tokenize='porter unicode61'
);

CREATE TABLE IF NOT EXISTS chat_index_mv (
    chat_id TEXT PRIMARY KEY,
    chat_title TEXT NOT NULL,
    scope TEXT NOT NULL,
    message_count INTEGER NOT NULL,
    first_id INTEGER NOT NULL,
    last_id INTEGER NOT NULL,
    first_at_ms INTEGER NOT NULL,
    last_at_ms INTEGER NOT NULL,
    last_user_id INTEGER,
    last_user_text TEXT
);

CREATE TRIGGER IF NOT EXISTS log_ai AFTER INSERT ON log BEGIN
    INSERT INTO log_fts(rowid, text, chat_title, chat_id)
    VALUES (new.id, new.text, new.chat_title, new.chat_id);

    INSERT INTO chat_index_mv(
        chat_id, chat_title, scope, message_count,
        first_id, last_id, first_at_ms, last_at_ms,
        last_user_id, last_user_text
    ) VALUES (
        new.chat_id, new.chat_title, new.scope, 1,
        new.id, new.id, new.at_ms, new.at_ms,
        CASE WHEN new.kind = 'user' THEN new.id ELSE NULL END,
        CASE WHEN new.kind = 'user' THEN substr(new.text, 1, 240) ELSE NULL END
    )
    ON CONFLICT(chat_id) DO UPDATE SET
        chat_title = excluded.chat_title,
        message_count = chat_index_mv.message_count + 1,
        last_id = excluded.last_id,
        last_at_ms = excluded.last_at_ms,
        last_user_id = COALESCE(excluded.last_user_id, chat_index_mv.last_user_id),
        last_user_text = COALESCE(excluded.last_user_text, chat_index_mv.last_user_text);
END;

CREATE TABLE IF NOT EXISTS tree_nodes (
    level INTEGER NOT NULL,
    idx INTEGER NOT NULL,
    first_id INTEGER NOT NULL,
    last_id INTEGER NOT NULL,
    text TEXT NOT NULL,
    bytes INTEGER NOT NULL,
    needs_compact INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (level, idx)
);
CREATE INDEX IF NOT EXISTS idx_tree_nodes_pending ON tree_nodes(level, needs_compact, idx);

CREATE TABLE IF NOT EXISTS view_state (
    slot INTEGER PRIMARY KEY,
    level INTEGER NOT NULL,
    idx INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS meta (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
"#;
