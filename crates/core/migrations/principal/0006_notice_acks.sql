-- Principal, step 6: per-person read and dismiss state for notices
-- (GET /api/notices, POST /api/notices/read, POST /api/notices/dismiss).
-- Not in PRINCIPAL.kept, so a person wipe clears it with the rest of the list.
CREATE TABLE IF NOT EXISTS notice_acks (
  id TEXT PRIMARY KEY,
  read_at INTEGER,
  dismissed_at INTEGER
);
CREATE INDEX IF NOT EXISTS notice_acks_time ON notice_acks (COALESCE(dismissed_at, read_at, 0));
