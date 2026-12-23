-- Which fragments the last admin must ask before leaving. Added before
-- a move can commit, so a missing or late list update cannot hide an app.
-- A check is not proof of ownership. Only the fragment can answer that.
CREATE TABLE org_app_checks (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  org TEXT NOT NULL,
  fragment TEXT NOT NULL,
  life TEXT NOT NULL,
  UNIQUE (org, fragment, life)
);
CREATE INDEX org_app_checks_life ON org_app_checks (fragment, life);
