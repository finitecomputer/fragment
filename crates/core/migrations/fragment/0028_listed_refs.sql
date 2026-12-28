-- Fragment, step 28: listed records kept by what each is about (docs/api.md,
-- "Listed records"; cell/src/listed.rs): each member's newest record of a
-- listed kind a channel and `ref`, a record with no `ref` being about its
-- channel, so a wait about one thing stands beside its poster's others.
-- `asks` is whom it asks, so a row carries what waits on its member first.
-- It starts as step 2's `listed`, each record about its channel; `listed`
-- itself stays, unread, for a release before this one to read
-- (docs/technical-debt-ledger.md, "The old listed table").
CREATE TABLE IF NOT EXISTS listed_refs (
  channel TEXT NOT NULL, principal TEXT NOT NULL, about TEXT NOT NULL, seq INTEGER NOT NULL, at INTEGER NOT NULL, kind TEXT NOT NULL,
  fields TEXT NOT NULL, asks TEXT, last INTEGER NOT NULL, PRIMARY KEY (channel, principal, about));
INSERT OR IGNORE INTO listed_refs (channel, principal, about, seq, at, kind, fields, asks, last)
  SELECT channel, principal, channel, seq, at, kind, fields, json_extract(fields, '$.asks'), last FROM listed;
