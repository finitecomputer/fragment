-- Principal, step 6: agreed per-chat destination shards for personal
-- Session Archive roll-up (`session_placements`; principal.rs), persisted
-- beside `person_own` (`sessions-placement-version`) so overlapping roll-up
-- runs across existing and new shards agree on one destination shard per
-- chat even across Durable Object hibernation or restart.
CREATE TABLE IF NOT EXISTS session_placements (
  key TEXT PRIMARY KEY,
  shard TEXT NOT NULL,
  at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS session_placements_shard ON session_placements (shard);
