-- Registry, step 23: operator-managed guest sign-in allowlist entries for
-- restricted deployments (e.g., team-only branch previews configured with
-- FRAGMENT_ALLOWED_EMAILS).
CREATE TABLE IF NOT EXISTS signin_allowlist (
  email TEXT PRIMARY KEY,
  added_at INTEGER NOT NULL,
  added_by TEXT NOT NULL,
  note TEXT
);
