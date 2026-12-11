-- FiniteAgent, step 1: an agent's runtime on the platform (docs/
-- cloudflare-v1.md, decision 15; cell/src/finite_agent/object.rs). All
-- it keeps is derived, and all of it goes when its agent leaves the
-- platform or ends.
--
-- `turns`: a record its agent was woken for, by its cause (with when it
-- was said: a chat made again under its name numbers its records anew), so
-- a record delivered twice is one turn; what its wake said of the agent
-- (its agent fragment, identity, owner and name); its state (`waiting`;
-- `running`, claimed, its end still to post: `end_body` once known, else
-- it was lost; `done`), when it was woken, may next be tried and ended,
-- and its tries. A done turn goes a day on.
CREATE TABLE IF NOT EXISTS turns (
  fragment TEXT NOT NULL, channel TEXT NOT NULL, seq INTEGER NOT NULL, at INTEGER NOT NULL, agent TEXT NOT NULL, identity TEXT NOT NULL, owner TEXT NOT NULL, name TEXT NOT NULL, state TEXT NOT NULL, woken_at INTEGER NOT NULL, next_at INTEGER NOT NULL, tries INTEGER NOT NULL DEFAULT 0, end_body TEXT, ended_at INTEGER, PRIMARY KEY (fragment, channel, seq, at));
CREATE INDEX IF NOT EXISTS turns_by_state ON turns (state, next_at);
-- Its memory (crates/finite-agent, `memory`): each message it read or
-- said (`log`), their words indexed (`log_fts`), each chat's counts
-- (`chat_index_mv`), and the summaries' tree and view it is shown.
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
