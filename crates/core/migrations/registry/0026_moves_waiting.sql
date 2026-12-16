-- Registry, step 26: an app's move to another owner, waiting for that
-- owner's yes (FIN-222; docs/cloudflare-v1.md, decision 70): one a
-- fragment, against the life it was offered from. `from_owner` and
-- `to_owner` are a person's identity or `org:<id>`; `offered_by`, the
-- person who offered it. It grants nothing: the fragment moves on the yes.
CREATE TABLE moves_waiting (
  fragment TEXT PRIMARY KEY,
  life TEXT NOT NULL,
  title TEXT NOT NULL,
  from_owner TEXT NOT NULL,
  to_owner TEXT NOT NULL,
  offered_by TEXT NOT NULL,
  offered_at INTEGER NOT NULL
);
CREATE INDEX moves_waiting_to ON moves_waiting (to_owner, offered_at);
-- a wipe takes those its person offered
CREATE INDEX moves_waiting_by ON moves_waiting (offered_by);
