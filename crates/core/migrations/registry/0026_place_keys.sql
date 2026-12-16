-- A private home's keys for its owner's other places (crates/core/src/
-- places.rs, `HomeOf`; docs/api.md, "Places"): one for each, by that
-- place's origin. Its secret is sealed for that place (cell/src/keys.rs
-- `seal`); `paired_at` is when the place took it, none until then. A key
-- the place revoked is forgotten here, and the next is made anew.
CREATE TABLE place_keys (
  place TEXT PRIMARY KEY,
  pubkey TEXT NOT NULL,
  sealed TEXT NOT NULL,
  made_at INTEGER NOT NULL,
  paired_at INTEGER
);
