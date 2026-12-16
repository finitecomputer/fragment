-- A person's places (crates/core/src/places.rs; docs/api.md, "Places"):
-- a key paired as one of their private homes names that home's origin,
-- and the one-use tickets that pair a key, or open a place's live list,
-- wait here (by their SHA-256) until redeemed or swept. A ticket names
-- its person and the place it is for; a pairing's, the key it adds.
ALTER TABLE keys ADD COLUMN place TEXT;
CREATE TABLE place_tickets (
  hash TEXT PRIMARY KEY,
  kind TEXT NOT NULL,
  identity TEXT NOT NULL,
  origin TEXT NOT NULL,
  key TEXT,
  expires_at INTEGER NOT NULL
);
CREATE INDEX place_tickets_expires ON place_tickets (expires_at);
CREATE INDEX place_tickets_identity ON place_tickets (identity, kind);
