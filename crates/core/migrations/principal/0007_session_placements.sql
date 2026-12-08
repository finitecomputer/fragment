-- Principal, step 7: agreed per-chat destination shards for personal
-- Session Archive roll-up (`session_placements`; principal.rs), persisted
-- beside `person_own` (`sessions-placement-version`) so overlapping roll-up
-- runs across existing and new shards agree on one destination shard per
-- chat and account for reserved capacity (`bytes`, `chunks`, `files`) even
-- across Durable Object hibernation or restart.
CREATE TABLE IF NOT EXISTS session_placements (
  key TEXT PRIMARY KEY,
  shard TEXT NOT NULL,
  lease TEXT NOT NULL DEFAULT '',
  bytes INTEGER NOT NULL DEFAULT 0,
  chunks INTEGER NOT NULL DEFAULT 0,
  files INTEGER NOT NULL DEFAULT 0,
  at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS session_placements_shard ON session_placements (shard);
