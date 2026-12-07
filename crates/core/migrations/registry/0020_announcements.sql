-- Registry, step 20: operator-published broadcast announcements
-- (/api/admin/notifications, surfaced in GET /api/notices).
CREATE TABLE IF NOT EXISTS announcements (
  id TEXT PRIMARY KEY,
  kind TEXT NOT NULL,
  audience TEXT NOT NULL,
  level TEXT NOT NULL,
  quiet INTEGER NOT NULL DEFAULT 1,
  title TEXT NOT NULL,
  text TEXT,
  action_label TEXT,
  action_open TEXT,
  created_at INTEGER NOT NULL,
  created_by TEXT NOT NULL,
  expires_at INTEGER,
  retracted_at INTEGER
);
CREATE INDEX IF NOT EXISTS announcements_active ON announcements (created_at DESC) WHERE retracted_at IS NULL;
